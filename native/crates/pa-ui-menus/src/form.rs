//! The form vocabulary of the Settings panel (`#pa-settings` in `client/src/scenes/OfficeScene.ts`),
//! at 1 rem = 20 px: a `.row` is a flex line with 0.5 rem between its children and 0.65 rem above
//! and below; a `.hint` is 0.8 rem text pulled 0.25 rem up under it; the panel's own buttons are a
//! 2 px bordered, bevelled box with their own type size.
//!
//! Every height here is ONE number per kind of row, taken from the common value in the original's
//! boxes: a line of FS Pixel Sans is as tall as its type size, and a row that holds an emoji is a
//! few pixels taller there only because the fallback font's line box is. Text is laid out with a
//! fixed line height for that reason.

use egui::{
    Align, Color32, CursorIcon, Layout, Pos2, Rect, Response, Role, Sense, Stroke, Ui, UiBuilder,
    WidgetInfo, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{RichText, TextHost, UserTextOpts, bevel_colored, user_text_ext};

/// `.row{margin:0.65rem 0}`: the gap between two rows.
pub const ROW_GAP: f32 = 13.0;
/// A hint sits under a row at `0.65rem - 0.25rem`: the row's bottom margin less the hint's pull-up.
pub const HINT_GAP: f32 = 8.0;
/// `.row` children are 0.5 rem apart.
pub const COL_GAP: f32 = 10.0;
/// A text input in a row keeps the width its `size` gives it; the label takes what is left.
pub const FIELD_W: f32 = 223.0;
/// Type size of a row label (`font-size:1rem`).
pub const LABEL: f32 = 20.0;
/// Type size of a hint (`0.8rem`).
pub const HINT: f32 = 16.0;
/// The grey of a disabled control: `opacity:0.5` over the panel.
const DISABLED: f32 = 0.5;
/// `#ece9e4`, the text of the update and server buttons.
pub const WIDE_TEXT: Color32 = Color32::from_rgb(0xec, 0xe9, 0xe4);
/// `#292725`, the fill of the update and server buttons.
pub const WIDE_FILL: Color32 = Color32::from_rgb(0x29, 0x27, 0x25);
/// `#141210`, the lower bevel of the update and server buttons.
pub const WIDE_BOTTOM: Color32 = Color32::from_rgb(0x14, 0x12, 0x10);
/// `#d7d9da`, the text of the user id's `<code>` and of the close glyph.
pub const CODE_TEXT: Color32 = Color32::from_rgb(0xd7, 0xd9, 0xda);

/// One line of text at `size` with a line box of the same height, not wrapped.
pub fn line(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    let mut sink = Vec::new();
    user_text_ext(
        ui,
        &RichText::plain(text),
        &UserTextOpts {
            size,
            line_height: size,
            color,
            selectable: false,
            wrap: false,
            ..UserTextOpts::default()
        },
        &mut sink,
    )
}

/// Wrapped text at `size`, every line `size` tall.
pub fn wrapped(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    let mut sink = Vec::new();
    user_text_ext(
        ui,
        &RichText::plain(text),
        &UserTextOpts {
            size,
            line_height: size,
            color,
            selectable: false,
            wrap: true,
            ..UserTextOpts::default()
        },
        &mut sink,
    )
}

/// A `.hint` under a row: 0.8 rem, the dim colour, wrapped.
pub fn hint_under_row(ui: &mut Ui, text: &str) {
    ui.add_space(HINT_GAP);
    wrapped(ui, text, HINT, DIM);
}

/// A full-width flex row `height` tall: children are laid out left to right, centred, 0.5 rem apart.
pub fn flex_row<R>(ui: &mut Ui, height: f32, add: impl FnOnce(&mut Ui, Rect) -> R) -> R {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.spacing_mut().item_spacing = vec2(COL_GAP, 0.0);
    add(&mut child, rect)
}

/// A `.row` of a label and a control: the control keeps [`FIELD_W`] at the right, the label (a
/// `flex:1` that takes what is left) is centred against it.
pub fn field_row<R>(
    ui: &mut Ui,
    height: f32,
    label: &str,
    control: impl FnOnce(&mut Ui, Rect) -> R,
) -> R {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let field = Rect::from_min_max(Pos2::new(rect.right() - FIELD_W, rect.top()), rect.max);
    let mut l = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                rect.min,
                Pos2::new(field.left() - COL_GAP, rect.bottom()),
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    line(&mut l, label, LABEL, TEXT);
    let mut c = ui.new_child(
        UiBuilder::new()
            .max_rect(field)
            .layout(Layout::left_to_right(Align::Center)),
    );
    c.spacing_mut().item_spacing = vec2(0.0, 0.0);
    control(&mut c, field)
}

/// The look of one of the panel's own buttons.
#[derive(Clone, Copy)]
pub struct BtnSpec {
    /// Type size.
    pub font: f32,
    /// Outer height.
    pub height: f32,
    /// Resting fill.
    pub fill: Color32,
    /// Label colour.
    pub text: Color32,
    /// The `inset 0 2px 0` strip.
    pub top: Color32,
    /// The `inset 0 -3px 0` strip.
    pub bottom: Color32,
}

impl BtnSpec {
    /// `#pa-account button` / `#pa-avatar button`: 0.9 rem, padding 0.4 rem, so 38 px tall.
    pub const ACCOUNT: BtnSpec = BtnSpec {
        font: 18.0,
        height: 38.0,
        fill: INSET,
        text: TEXT,
        top: BEVEL_TOP,
        bottom: BEVEL_BOTTOM,
    };
    /// `.pa-b`: 0.85 rem, padding 0.4 by 0.7 rem, so 37 px tall; `height` is stretched by a flex
    /// line (a 39 px input beside it makes it 39).
    pub const PA_B: BtnSpec = BtnSpec {
        font: 17.0,
        height: 37.0,
        fill: INSET,
        text: TEXT,
        top: BEVEL_TOP,
        bottom: BEVEL_BOTTOM,
    };
    /// `.pa-b.primary`.
    pub const PA_B_PRIMARY: BtnSpec = BtnSpec {
        font: 17.0,
        height: 37.0,
        fill: PRIMARY,
        text: Color32::WHITE,
        top: PRIMARY_TOP,
        bottom: PRIMARY_BOTTOM,
    };
    /// A dialog's button (`#pa-modal button`): 1 rem, padding 0.5 by 0.9 rem, so 44 px tall.
    pub const DIALOG: BtnSpec = BtnSpec {
        font: 20.0,
        height: 44.0,
        fill: INSET,
        text: TEXT,
        top: BEVEL_TOP,
        bottom: BEVEL_BOTTOM,
    };
    /// `#pa-modal button.ok`.
    pub const DIALOG_OK: BtnSpec = BtnSpec {
        fill: PRIMARY,
        text: Color32::WHITE,
        top: PRIMARY_TOP,
        bottom: PRIMARY_BOTTOM,
        ..BtnSpec::DIALOG
    };
    /// `#pa-modal button.danger`.
    pub const DIALOG_DANGER: BtnSpec = BtnSpec {
        fill: DANGER,
        text: pa_kit::DANGER_TEXT,
        top: DANGER_TOP,
        bottom: DANGER_BOTTOM,
        ..BtnSpec::DIALOG
    };
    /// A button of the pets card: 0.95 rem, padding 0.4 rem, so 39 px tall.
    pub const PETS: BtnSpec = BtnSpec {
        font: 19.0,
        height: 39.0,
        fill: INSET,
        text: TEXT,
        top: BEVEL_TOP,
        bottom: BEVEL_BOTTOM,
    };
    /// `#pa-check-updates` / `#pa-change-server`: 0.95 rem, padding 0.55 rem, so 45 px tall.
    pub const WIDE: BtnSpec = BtnSpec {
        font: 19.0,
        height: 45.0,
        fill: WIDE_FILL,
        text: WIDE_TEXT,
        top: BEVEL_TOP,
        bottom: WIDE_BOTTOM,
    };
}

/// One of the panel's buttons, `width` wide (`None` = the line), its label centred, radius 0.35 rem.
/// A disabled one is `opacity:0.5` and does nothing.
pub fn button(
    ui: &mut Ui,
    label: &str,
    spec: BtnSpec,
    width: Option<f32>,
    enabled: bool,
) -> Response {
    let w = width.unwrap_or_else(|| ui.available_width());
    let (rect, resp) = ui.allocate_exact_size(vec2(w, spec.height), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let hover = enabled && resp.hovered();
        let fill = if !hover {
            spec.fill
        } else if spec.fill == PRIMARY {
            pa_kit::PRIMARY_HOVER
        } else {
            pa_kit::HOVER_FILL
        };
        let a = if enabled { 1.0 } else { DISABLED };
        let p = ui.painter();
        bevel_colored(
            p,
            rect,
            0.35 * REM,
            fill.gamma_multiply(a),
            spec.top.gamma_multiply(a),
            spec.bottom.gamma_multiply(a),
        );
        centered(ui, rect, label, spec.font, spec.text.gamma_multiply(a));
    }
    resp
}

/// `text` centred in `rect`, one line `size` tall.
pub fn centered(ui: &Ui, rect: Rect, text: &str, size: f32, color: Color32) {
    let host = TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(text),
        size,
        size.round(),
        color,
        None,
        pa_text::Align::Start,
    );
    let (w, h) = layout.size();
    host.paint(
        ui.painter(),
        Pos2::new(rect.center().x - w / 2.0, rect.center().y - h / 2.0),
        &layout,
        None,
    );
}

/// Chromium's own accent, `#0075ff`: Settings sets no `accent-color`, so its checkboxes and its
/// range input are the browser's blue, where the Mumble panel tints its controls red.
pub const ACCENT: Color32 = Color32::from_rgb(0x00, 0x75, 0xff);
/// The unfilled part of a range input's track.
const TRACK: Color32 = Color32::from_rgb(0xef, 0xef, 0xef);

/// An `<input type=range>` in Chromium's default look: an 8 px rounded track, [`ACCENT`] up to a
/// 16 px thumb and light grey after it. `width` is its outer width, 20 px tall. Arrow keys move a
/// focused slider by `step`. The response is marked changed when `value` moved.
pub fn accent_slider(
    ui: &mut Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    width: f32,
) -> Response {
    const THUMB: f32 = 8.0;
    let (lo, hi) = (*range.start(), *range.end());
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, LABEL), Sense::click_and_drag());
    let snap = |v: f32| (lo + ((v - lo) / step).round() * step).clamp(lo, hi);
    let (x0, x1) = (rect.left() + THUMB, rect.right() - THUMB);
    let old = *value;
    if let Some(p) = resp.interact_pointer_pos() {
        *value = snap(lo + ((p.x - x0) / (x1 - x0)).clamp(0.0, 1.0) * (hi - lo));
    }
    if resp.has_focus() {
        let (dec, inc) = ui.input(|i| {
            (
                i.num_presses(egui::Key::ArrowLeft) + i.num_presses(egui::Key::ArrowDown),
                i.num_presses(egui::Key::ArrowRight) + i.num_presses(egui::Key::ArrowUp),
            )
        });
        if dec + inc > 0 {
            *value = snap(*value + (inc as f32 - dec as f32) * step);
        }
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if *value != old {
        resp.mark_changed();
    }
    let shown = *value;
    resp.widget_info(|| WidgetInfo::slider(true, f64::from(shown), label));
    if ui.is_rect_visible(rect) {
        let t = ((shown - lo) / (hi - lo)).clamp(0.0, 1.0);
        let cx = x0 + t * (x1 - x0);
        let track = Rect::from_min_max(
            Pos2::new(rect.left(), rect.center().y - 4.0),
            Pos2::new(rect.right(), rect.center().y + 4.0),
        );
        let p = ui.painter();
        p.rect_filled(track, 4.0, TRACK);
        p.rect_filled(
            Rect::from_min_max(track.min, Pos2::new(cx, track.bottom())),
            4.0,
            ACCENT,
        );
        p.circle_filled(Pos2::new(cx, rect.center().y), THUMB, ACCENT);
    }
    resp
}

/// A native-looking `<input type=checkbox>` and its `<label>`: Chromium's 13 px box 4 px in from
/// the row's edge (white, or the primary red with a white tick), the label 26 px after it. The
/// whole row toggles. Returns true when it was toggled this frame.
pub fn check_line(ui: &mut Ui, text: &str, on: &mut bool, height: f32) -> bool {
    const BOX: f32 = 13.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let checked = *on;
    resp.widget_info(|| {
        let mut w = WidgetInfo::selected(Role::CheckBox, true, checked, text);
        w.label = Some(text.to_owned());
        w
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let b = Rect::from_min_size(
        Pos2::new(rect.left() + 4.0, rect.center().y - BOX / 2.0),
        vec2(BOX, BOX),
    );
    let p = ui.painter();
    if checked {
        p.rect_filled(b, 2.0, ACCENT);
        let (l, t) = (b.left(), b.top());
        let tick = Stroke::new(2.0, Color32::WHITE);
        p.line_segment(
            [
                Pos2::new(l + 0.22 * BOX, t + 0.52 * BOX),
                Pos2::new(l + 0.42 * BOX, t + 0.72 * BOX),
            ],
            tick,
        );
        p.line_segment(
            [
                Pos2::new(l + 0.42 * BOX, t + 0.72 * BOX),
                Pos2::new(l + 0.80 * BOX, t + 0.28 * BOX),
            ],
            tick,
        );
    } else {
        // Chromium's unticked box: white with a 1 px `#767676` edge.
        p.rect(
            b,
            2.0,
            Color32::WHITE,
            Stroke::new(1.0, Color32::from_rgb(0x76, 0x76, 0x76)),
            egui::StrokeKind::Inside,
        );
    }
    // The words belong to the checkbox's own node, so they are painted, not added as a line.
    let host = TextHost::of(ui.ctx());
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(text),
        LABEL,
        LABEL,
        TEXT,
        None,
        pa_text::Align::Start,
    );
    let th = layout.size().1;
    host.paint(
        ui.painter(),
        Pos2::new(rect.left() + 30.0, rect.center().y - th / 2.0),
        &layout,
        None,
    );
    if resp.clicked() {
        *on = !*on;
        true
    } else {
        false
    }
}

/// The width a one-line `text` takes at `size`.
pub fn text_width(ui: &Ui, text: &str, size: f32) -> f32 {
    let host = TextHost::of(ui.ctx());
    host.layout(
        ui.ctx(),
        &RichText::plain(text),
        size,
        size.round(),
        TEXT,
        None,
        pa_text::Align::Start,
    )
    .size()
    .0
}

/// The outer width of a `.pa-b` holding `label`: 0.7 rem of padding either side and the border.
pub fn pa_b_width(ui: &Ui, label: &str) -> f32 {
    text_width(ui, label, BtnSpec::PA_B.font).ceil() + 2.0 * 0.7 * REM + 2.0 * BORDER_WIDTH
}

/// A flex line like [`flex_row`] with its own gap between the children.
pub fn flex_row_gap<R>(
    ui: &mut Ui,
    height: f32,
    gap: f32,
    add: impl FnOnce(&mut Ui, Rect) -> R,
) -> R {
    flex_row(ui, height, |ui, rect| {
        ui.spacing_mut().item_spacing.x = gap;
        add(ui, rect)
    })
}

/// Capital letters set with `letter-spacing`: each letter at its own advance plus `spacing`, since
/// a text layout has no letter-spacing. `name` is what the line says to assistive technology (the
/// text as written, before the capitals). `height` is the line, `indent` the margin in front.
pub fn spaced(
    ui: &mut Ui,
    text: &str,
    name: &str,
    size: f32,
    spacing: f32,
    color: Color32,
    indent: f32,
    height: f32,
) {
    let host = TextHost::of(ui.ctx());
    let glyphs: Vec<_> = text
        .chars()
        .map(|c| {
            host.layout(
                ui.ctx(),
                &RichText::plain(c.to_string()),
                size,
                size.round(),
                color,
                None,
                pa_text::Align::Start,
            )
        })
        .collect();
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
    let mut x = rect.left() + indent;
    for g in &glyphs {
        host.paint(ui.painter(), Pos2::new(x, rect.top()), g, None);
        x += g.size().0 + spacing;
    }
}

/// `.pa-input`: 0.95 rem, padding 0.4 rem, so 39 px tall, and the height a `.pa-b` beside it
/// stretches to.
pub const FIELD_ROW_SKIN: f32 = 39.0;

/// The `<label>` of a dialog `.fld`: 0.78 rem capitals with `letter-spacing:.5px`, the dim colour,
/// 16 px tall and 0.3 rem above what it names.
pub fn fld_label(ui: &mut Ui, text: &str) {
    spaced(
        ui,
        &text.to_uppercase(),
        text,
        0.78 * REM,
        0.5,
        DIM,
        0.0,
        16.0,
    );
    ui.add_space(0.3 * REM);
}

/// Gives text that was painted straight through the text host a node of its own, so it has a name
/// for assistive technology like every other line (`WidgetInfo` label = the text).
pub fn name_node(ui: &Ui, rect: Rect, text: &str) {
    let id = ui.scope_id().with((
        "pa-ui-menus/name",
        text,
        rect.min.x as i32,
        rect.min.y as i32,
    ));
    ui.interact(rect, id, Sense::hover())
        .widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
}

/// The outer width of a dialog button holding `label`: 0.9 rem of padding either side.
pub fn dialog_button_width(ui: &Ui, label: &str) -> f32 {
    text_width(ui, label, BtnSpec::DIALOG.font).ceil() + 2.0 * 0.9 * REM + 2.0 * BORDER_WIDTH
}
