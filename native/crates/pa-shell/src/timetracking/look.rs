//! The clock panel's own chrome: the buttons, labels and rules of `TimeTrackingUI.ts`'s style
//! block, which sizes them itself instead of using the shared `.pa-b` (a `.pa-b` here is stretched
//! to a third of the row, and `.cfg`, `.save` and `.off` are not `.pa-b` at all).
//!
//! Every height is ONE number per kind of row. The original's rows differ by a few pixels among
//! themselves where an emoji or a symbol from a fallback font makes a line taller, and that jitter
//! is not reproduced.

use egui::{Color32, CursorIcon, Pos2, Rect, Response, Role, Sense, Stroke, Ui, WidgetInfo, vec2};
use pa_kit::tokens::{
    BEVEL_BOTTOM, BEVEL_TOP, BORDER, DANGER, DANGER_BOTTOM, DANGER_TOP, DIM, INSET, LINK, SURFACE,
    TEXT,
};
use pa_kit::{
    FieldLook, HOVER_FILL, KitIntent, SEPARATOR, TextHost, UserTextOpts, bevel_colored,
    user_text_ext,
};
use pa_text::Align;

pub(super) use pa_kit::tokens::REM;

/// Horizontal gap of a row of buttons (`gap:0.4rem`).
pub(super) const GAP: f32 = 0.4 * REM;
/// Height of the status line under the total: the glyph's line, which is the taller of the two.
pub(super) const STATE_ROW: f32 = 23.0;
/// The back button's height (`padding:0.2rem 0.5rem` around a 0.9 rem line, plus the border).
pub(super) const BACK_HEIGHT: f32 = 36.0;
/// `.pa-input` (0.95 rem, 39 px tall).
pub(super) const FIELD: FieldLook = FieldLook::SKIN;
/// Line height of `.err` and `.warn` (0.8 rem at 1.45 is 23.2 px; a layout is whole pixels).
pub(super) const NOTE_LINE: f32 = 23.0;
/// `.err`, `#f0696e`.
pub(super) const ERR: Color32 = Color32::from_rgb(0xf0, 0x69, 0x6e);
/// `.warn`, `#e0b062`.
pub(super) const WARNING: Color32 = Color32::from_rgb(0xe0, 0xb0, 0x62);

/// The look of one bevelled button of this panel.
#[derive(Clone, Copy)]
pub(super) struct Btn {
    font: f32,
    height: f32,
    fill: Color32,
    hover: Color32,
    text: Color32,
    top: Color32,
    bottom: Color32,
}

/// `.cfg`: 0.85 rem, muted text, 42 px tall.
pub(super) const CFG: Btn = Btn {
    font: 17.0,
    height: 42.0,
    fill: INSET,
    hover: HOVER_FILL,
    text: Color32::from_rgb(0xad, 0xb0, 0xb2),
    top: BEVEL_TOP,
    bottom: BEVEL_BOTTOM,
};
/// `.save`: 0.95 rem, `#292725` with `#ece9e4` text and a `#141210` lower edge, 43 px tall. Not the
/// red of a primary button: the original's Connect is as plain as a `.pa-b`.
pub(super) const SAVE: Btn = Btn {
    font: 19.0,
    height: 43.0,
    fill: Color32::from_rgb(0x29, 0x27, 0x25),
    hover: Color32::from_rgb(0x29, 0x27, 0x25),
    text: Color32::from_rgb(0xec, 0xe9, 0xe4),
    top: BEVEL_TOP,
    bottom: Color32::from_rgb(0x14, 0x12, 0x10),
};
/// `.off`: the danger red.
pub(super) const OFF: Btn = Btn {
    font: 19.0,
    height: 43.0,
    fill: DANGER,
    hover: DANGER,
    text: Color32::from_rgb(0xf1, 0xd0, 0xd6),
    top: DANGER_TOP,
    bottom: DANGER_BOTTOM,
};
/// `.pa-b` in `.acts`: 0.85 rem, 43 px tall (the row is as tall as its tallest glyph).
const ACTION: Btn = Btn {
    font: 17.0,
    height: 43.0,
    fill: INSET,
    hover: HOVER_FILL,
    text: TEXT,
    top: BEVEL_TOP,
    bottom: BEVEL_BOTTOM,
};

/// `c` at `k` opacity over the panel's surface.
fn over_panel(c: Color32, k: f32) -> Color32 {
    let mix = |a: u8, b: u8| (f32::from(a) * k + f32::from(b) * (1.0 - k)).round() as u8;
    Color32::from_rgb(
        mix(c.r(), SURFACE.r()),
        mix(c.g(), SURFACE.g()),
        mix(c.b(), SURFACE.b()),
    )
}

/// A button `width` px wide (or the available width) with its label centred. A disabled one is
/// drawn at 0.4 opacity, as `button:disabled` is.
fn button(
    ui: &mut Ui,
    label: &str,
    name: &str,
    look: Btn,
    width: Option<f32>,
    enabled: bool,
    radius: f32,
    font: f32,
) -> Response {
    let size = vec2(width.unwrap_or_else(|| ui.available_width()), look.height);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        // `button:disabled{opacity:0.4}` fades the whole button, border included, over the panel.
        let k = if enabled { 1.0 } else { 0.4 };
        let fade = |c: Color32| if enabled { c } else { over_panel(c, k) };
        let mut fill = if enabled && resp.hovered() {
            look.hover
        } else {
            look.fill
        };
        if enabled && resp.is_pointer_button_down_on() {
            fill = fill.gamma_multiply(0.88);
        }
        bevel_colored(
            ui.painter(),
            rect,
            radius,
            fade(fill),
            fade(look.top),
            fade(look.bottom),
        );
        if !enabled {
            ui.painter().rect_stroke(
                rect,
                radius,
                Stroke::new(2.0, fade(BORDER)),
                egui::StrokeKind::Inside,
            );
        }
        let host = TextHost::of(ui.ctx());
        let layout = host.layout(
            ui.ctx(),
            &pa_kit::RichText::plain(label),
            font,
            font.round(),
            look.text.gamma_multiply(k),
            None,
            Align::Start,
        );
        let (tw, th) = layout.size();
        host.paint(
            ui.painter(),
            Pos2::new(rect.center().x - tw / 2.0, rect.center().y - th / 2.0),
            &layout,
            None,
        );
    }
    resp
}

/// `.cfg`, `.save` or `.off`: full width, radius 0.35 rem.
pub(super) fn plain_btn(ui: &mut Ui, label: &str, look: Btn, enabled: bool) -> Response {
    button(ui, label, label, look, None, enabled, 0.35 * REM, look.font)
}

/// One of the three punch buttons, `width` px wide.
pub(super) fn action_btn(ui: &mut Ui, label: &str, width: f32, enabled: bool) -> Response {
    button(
        ui,
        label,
        label,
        ACTION,
        Some(width),
        enabled,
        0.35 * REM,
        ACTION.font,
    )
}

/// `.back`: 0.9 rem glyph, padding 0.5 rem, 45.6 px wide.
pub(super) fn back_btn(ui: &mut Ui, name: &str) -> Response {
    let look = Btn {
        font: 18.0,
        height: BACK_HEIGHT,
        ..ACTION
    };
    button(
        ui,
        "\u{25C0}",
        name,
        look,
        Some(45.6),
        true,
        0.35 * REM,
        18.0,
    )
}

/// A paragraph the code wrote or a server answered, wrapped, at a fixed line height.
pub(super) fn paragraph(ui: &mut Ui, text: &str, size: f32, line: f32, color: Color32) {
    let mut sink: Vec<KitIntent> = Vec::new();
    user_text_ext(
        ui,
        &pa_kit::RichText::plain(text),
        &UserTextOpts {
            size,
            line_height: line,
            color,
            wrap: true,
            selectable: false,
            align: Align::Start,
        },
        &mut sink,
    );
}

/// `.hint`: 0.8 rem, line-height 1.5, dim. Selectable like the page text it is.
pub(super) fn hint(ui: &mut Ui, text: &str, out: &mut Vec<KitIntent>) {
    user_text_ext(
        ui,
        &pa_kit::RichText::plain(text),
        &UserTextOpts {
            size: 16.0,
            line_height: 24.0,
            color: DIM,
            wrap: true,
            selectable: true,
            align: Align::Start,
        },
        out,
    );
}

/// `label.lbl`: 0.85 rem, dim, 0.55 rem above and 0.15 rem below.
pub(super) fn field_label(ui: &mut Ui, text: &str) {
    ui.add_space(0.55 * REM);
    paragraph(ui, text, 17.0, 17.0, DIM);
    ui.add_space(0.15 * REM);
}

/// `.suggest`: "Suggested: " in dim and the address as a link (blue, underlined), one 16 px line
/// of 0.8 rem. Returns the link's response.
pub(super) fn suggestion(ui: &mut Ui, address: &str) -> Response {
    let host = TextHost::of(ui.ctx());
    let line = |text: &str, color: Color32| {
        host.layout(
            ui.ctx(),
            &pa_kit::RichText::plain(text),
            16.0,
            16.0,
            color,
            None,
            Align::Start,
        )
    };
    let lead = line("Suggested: ", DIM);
    let target = line(address, LINK);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    let lead_w = lead.size().0.ceil();
    let link_rect = Rect::from_min_size(
        Pos2::new(rect.left() + lead_w, rect.top()),
        vec2(target.size().0.ceil(), 16.0),
    );
    let resp = ui.interact(link_rect, ui.scope_id().with("suggestion"), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, address));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        host.paint(p, rect.min, &lead, None);
        host.paint(p, link_rect.min, &target, None);
        p.line_segment(
            [
                Pos2::new(link_rect.left(), link_rect.bottom() - 1.0),
                Pos2::new(link_rect.right(), link_rect.bottom() - 1.0),
            ],
            Stroke::new(1.0, LINK),
        );
    }
    resp
}

/// The line under `.subhead`: 0.5 rem of padding with its lighter last row, then the 2 px rule,
/// and 0.3 rem to the first label (which carries a larger margin of its own, so none is added).
pub(super) fn subhead_rule(ui: &mut Ui) {
    let pad = 0.5 * REM;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), pad + 2.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(
        Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + pad - 1.0),
            Pos2::new(rect.right(), rect.top() + pad),
        ),
        0.0,
        SEPARATOR,
    );
    p.rect_filled(
        Rect::from_min_max(Pos2::new(rect.left(), rect.top() + pad), rect.max),
        0.0,
        BORDER,
    );
}

/// A centred line of `parts` (text, size, colour), `gap` px apart, in a row `height` px tall.
pub(super) fn centered(ui: &mut Ui, parts: &[(&str, f32, Color32)], gap: f32, height: f32) {
    let host = TextHost::of(ui.ctx());
    let layouts: Vec<_> = parts
        .iter()
        .map(|(t, size, color)| {
            host.layout(
                ui.ctx(),
                &pa_kit::RichText::plain(*t),
                *size,
                size.round(),
                *color,
                None,
                Align::Start,
            )
        })
        .collect();
    let total: f32 =
        layouts.iter().map(|l| l.size().0.ceil()).sum::<f32>() + gap * (parts.len() as f32 - 1.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let mut x = rect.center().x - total / 2.0;
    for (i, ((text, _, _), l)) in parts.iter().zip(&layouts).enumerate() {
        let (w, h) = l.size();
        let at = Pos2::new(x, rect.center().y - h / 2.0);
        // Each part is its own label for AccessKit, as each is its own element in the original.
        let part = ui.interact(
            Rect::from_min_size(at, vec2(w.ceil(), h.ceil())),
            ui.scope_id().with(("centered", *text, i)),
            Sense::hover(),
        );
        part.widget_info(|| WidgetInfo::labeled(Role::Label, true, *text));
        if ui.is_rect_visible(rect) {
            host.paint(ui.painter(), at, l, None);
        }
        x += w.ceil() + gap;
    }
}
