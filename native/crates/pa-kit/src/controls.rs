//! The form controls of the original client that are NOT `.pa-*` classes: a `<select>`, an
//! `<input type=range>`, an `<input type=checkbox>` and the round toggle track. The original gets
//! the first three from Chromium (tinted with `accent-color:#c51a1b`) and styles the select itself,
//! so there is no class to port, only a look: this file is that look, measured off pictures of the
//! original at 1 rem = 20 px (`native/scripts/ui-compare.sh`).
//!
//! They exist here because the alternative is egui's stock widgets, which is what the panels used
//! at first: a blue-grey slider, a square tick box and a grey dropdown in the middle of the house
//! skin. A view never reaches for `egui::Slider`, `egui::ComboBox` or `Ui::checkbox`.

use std::hash::Hash;
use std::ops::RangeInclusive;

use egui::{
    Color32, CornerRadius, CursorIcon, Key, Pos2, Rect, Response, Role, Sense, Shape, Stroke,
    StrokeKind, Ui, WidgetInfo, vec2,
};

use crate::draw::bevel_box;
use crate::tokens::*;
use crate::widgets::HOVER_FILL;

/// The unfilled part of a slider's track and an unticked box: Chromium's own light grey.
const CONTROL_LIGHT: Color32 = Color32::from_rgb(0xef, 0xef, 0xef);
/// The caret of a dropdown (`#9aa0b8`, the SVG in `.pa-select`).
const CARET: Color32 = Color32::from_rgb(0x9a, 0xa0, 0xb8);

/// How one dropdown is sized. The original has two: the form select (`.pa-select`) and the small
/// one inside a row of the Mumble tree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectLook {
    /// Outer height, px.
    pub height: f32,
    /// Horizontal padding inside the border, px.
    pub pad_x: f32,
    /// Corner radius, px.
    pub radius: f32,
    /// The dark `inset 0 -3px 0 #050505` strip (`.pa-select` has it, a panel's own select not).
    pub bottom_bevel: bool,
    /// Type size, px.
    pub font: f32,
    /// `.pa-select` strips the browser's arrow and draws a filled triangle; a select the skin
    /// does not touch keeps Chromium's own chevron.
    pub chevron: bool,
}

impl SelectLook {
    /// A panel's device picker: `padding:0.4rem`, `font:0.85rem`, radius 0.35 rem, top bevel only.
    pub const FORM: SelectLook = SelectLook {
        height: 39.0,
        pad_x: 0.4 * REM,
        radius: 0.35 * REM,
        bottom_bevel: false,
        font: 0.85 * REM,
        chevron: true,
    };
    /// `.pa-select`: `padding:0.4rem 0.55rem`, both bevels.
    pub const SKIN: SelectLook = SelectLook {
        height: 38.0,
        pad_x: 0.55 * REM,
        radius: 0.35 * REM,
        bottom_bevel: true,
        font: 0.95 * REM,
        chevron: false,
    };
    /// The per-user volume in a Mumble row: `padding:0.1rem 0.15rem`, radius 0.3 rem, no bevel.
    pub const ROW: SelectLook = SelectLook {
        height: 26.0,
        pad_x: 0.3 * REM,
        radius: 0.3 * REM,
        bottom_bevel: false,
        font: 0.78 * REM,
        chevron: true,
    };
}

/// A dropdown: the closed box shows `selected_text`, `items` fills the list (use
/// [`select_item`]). `width` is the outer width. Returns the closed box's response.
pub fn select(
    ui: &mut Ui,
    id_salt: impl Hash + std::fmt::Debug,
    selected_text: &str,
    width: f32,
    look: SelectLook,
    items: impl FnOnce(&mut Ui),
) -> Response {
    let enabled = ui.is_enabled();
    let resp = ui
        .scope(|ui| {
            let v = ui.visuals_mut();
            for w in [
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
                &mut v.widgets.open,
                &mut v.widgets.noninteractive,
            ] {
                w.weak_bg_fill = INSET;
                w.bg_fill = INSET;
                w.bg_stroke = Stroke::new(BORDER_WIDTH, BORDER);
                w.corner_radius = CornerRadius::from(look.radius);
                w.expansion = 0.0;
            }
            v.widgets.hovered.weak_bg_fill = HOVER_FILL;
            v.widgets.open.weak_bg_fill = HOVER_FILL;
            let s = ui.spacing_mut();
            s.interact_size.y = look.height;
            s.button_padding = vec2(look.pad_x + BORDER_WIDTH, 0.0);
            s.icon_width = 10.0;
            s.icon_spacing = 0.4 * REM;
            egui::ComboBox::from_id_salt(id_salt)
                .selected_text(egui::RichText::new(selected_text).size(look.font))
                .width(width)
                .truncate()
                .icon(move |ui, rect, _, _| {
                    let c = rect.center();
                    if look.chevron {
                        let s = Stroke::new(2.0, TEXT);
                        let p = ui.painter();
                        p.line_segment(
                            [Pos2::new(c.x - 4.5, c.y - 2.0), Pos2::new(c.x, c.y + 2.5)],
                            s,
                        );
                        p.line_segment(
                            [Pos2::new(c.x, c.y + 2.5), Pos2::new(c.x + 4.5, c.y - 2.0)],
                            s,
                        );
                    } else {
                        // The 10 by 7 triangle of the original's SVG, pointing down.
                        ui.painter().add(Shape::convex_polygon(
                            vec![
                                Pos2::new(c.x - 5.0, c.y - 3.5),
                                Pos2::new(c.x + 5.0, c.y - 3.5),
                                Pos2::new(c.x, c.y + 3.5),
                            ],
                            CARET,
                            Stroke::NONE,
                        ));
                    }
                })
                .show_ui(ui, |ui| {
                    let v = ui.visuals_mut();
                    v.selection.bg_fill = SEGMENT_ON;
                    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
                    v.widgets.hovered.weak_bg_fill = HOVER_FILL;
                    v.widgets.hovered.bg_stroke = Stroke::NONE;
                    v.widgets.active.bg_stroke = Stroke::NONE;
                    ui.style_mut().override_font_id = Some(egui::FontId::proportional(look.font));
                    items(ui);
                })
                .response
        })
        .inner;
    if enabled && ui.is_rect_visible(resp.rect) {
        // `box-shadow: inset 0 2px 0 #4a4744` (and the dark strip where the look has one): the
        // stock dropdown cannot draw them, so they go over its fill, clear of the text.
        let inner = resp.rect.shrink(BORDER_WIDTH);
        let inset = (look.radius - BORDER_WIDTH).max(0.0) * 0.55;
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(inner.left() + inset, inner.top()),
                Pos2::new(inner.right() - inset, inner.top() + 2.0),
            ),
            0.0,
            BEVEL_TOP,
        );
        if look.bottom_bevel {
            ui.painter().rect_filled(
                Rect::from_min_max(
                    Pos2::new(inner.left() + inset, inner.bottom() - 3.0),
                    Pos2::new(inner.right() - inset, inner.bottom()),
                ),
                0.0,
                BEVEL_BOTTOM,
            );
        }
    }
    resp
}

/// One entry of a [`select`] list; `true` when it was picked.
pub fn select_item(ui: &mut Ui, selected: bool, text: &str) -> bool {
    ui.selectable_label(selected, text).clicked()
}

/// A slider drawn as Chromium draws `<input type=range>` under `accent-color:#c51a1b`: an 8 px
/// rounded track, red up to the thumb and light after it, and a 16 px red thumb. `width` is the
/// outer width; the control is 20 px tall, the height of a form row. Arrow keys move a focused
/// slider by one `step`. Returns the response, marked changed when `value` moved.
pub fn slider(
    ui: &mut Ui,
    label: &str,
    value: &mut f32,
    range: RangeInclusive<f32>,
    step: f32,
    width: f32,
) -> Response {
    const THUMB: f32 = 8.0;
    let (lo, hi) = (*range.start(), *range.end());
    let (rect, mut resp) =
        ui.allocate_exact_size(vec2(width.max(4.0 * THUMB), 20.0), Sense::click_and_drag());
    let enabled = ui.is_enabled();
    let snap = |v: f32| {
        let v = if step > 0.0 {
            lo + ((v - lo) / step).round() * step
        } else {
            v
        };
        v.clamp(lo, hi)
    };
    let (x0, x1) = (rect.left() + THUMB, rect.right() - THUMB);
    let old = *value;
    if enabled {
        if let Some(p) = resp.interact_pointer_pos() {
            let t = ((p.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
            *value = snap(lo + t * (hi - lo));
        }
        if resp.has_focus() {
            let (dec, inc) = ui.input(|i| {
                (
                    i.num_presses(Key::ArrowLeft) + i.num_presses(Key::ArrowDown),
                    i.num_presses(Key::ArrowRight) + i.num_presses(Key::ArrowUp),
                )
            });
            if dec + inc > 0 {
                let unit = if step > 0.0 { step } else { (hi - lo) / 100.0 };
                *value = snap(*value + (inc as f32 - dec as f32) * unit);
            }
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
    if *value != old {
        resp.mark_changed();
    }
    let shown = *value;
    resp.widget_info(|| WidgetInfo::slider(enabled, f64::from(shown), label));
    if ui.is_rect_visible(rect) {
        let t = if hi > lo {
            ((shown - lo) / (hi - lo)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cx = x0 + t * (x1 - x0);
        let track = Rect::from_min_max(
            Pos2::new(rect.left(), rect.center().y - 4.0),
            Pos2::new(rect.right(), rect.center().y + 4.0),
        );
        // A dead control is dimmed AND greyed in the original (`filter:grayscale(.4)`); the
        // dimming is egui's, the greying is this.
        let red = if enabled {
            PRIMARY
        } else {
            PRIMARY.lerp_to_gamma(Color32::from_gray(0x4c), 0.4)
        };
        let p = ui.painter();
        p.rect_filled(track, 4.0, CONTROL_LIGHT);
        p.rect_filled(
            Rect::from_min_max(track.min, Pos2::new(cx, track.bottom())),
            4.0,
            red,
        );
        p.circle_filled(Pos2::new(cx, rect.center().y), THUMB, red);
        if resp.has_focus() && crate::draw::focus_visible(ui.ctx()) {
            p.circle_stroke(
                Pos2::new(cx, rect.center().y),
                THUMB + 2.0,
                Stroke::new(2.0, LINK),
            );
        }
    }
    resp
}

/// A tick box with its label, as `.chk` in the original: a 0.95 rem box (white, or the primary red
/// with a white tick), 0.5 rem of gap, the label at 0.88 rem in the muted colour. The whole row
/// toggles. Returns the response, marked changed when `checked` flipped.
pub fn checkbox(ui: &mut Ui, checked: &mut bool, label: &str) -> Response {
    const BOX: f32 = 0.95 * REM;
    let enabled = ui.is_enabled();
    // The label is painted, not added as a widget: the box and its words are ONE control (a
    // `<label>` around an `<input>`), so they are one node with one name.
    let host = crate::host::TextHost::of(ui.ctx());
    let size = 0.88 * REM;
    let color = if enabled {
        MUTED
    } else {
        MUTED.gamma_multiply(0.5)
    };
    let layout = host.layout(
        ui.ctx(),
        &pa_text::RichText::plain(label),
        size,
        size.round(),
        color,
        None,
        pa_text::Align::Start,
    );
    let (tw, th) = layout.size();
    let gap = 0.5 * REM;
    let (row, mut resp) =
        ui.allocate_exact_size(vec2(BOX + gap + tw.ceil(), BOX.max(th)), Sense::click());
    let rect = Rect::from_min_size(
        Pos2::new(row.left(), row.center().y - BOX / 2.0),
        vec2(BOX, BOX),
    );
    if ui.is_rect_visible(row) {
        host.paint(
            ui.painter(),
            Pos2::new(rect.right() + gap, row.center().y - th / 2.0),
            &layout,
            None,
        );
    }
    if enabled && resp.clicked() {
        *checked = !*checked;
        resp.mark_changed();
    }
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let on = *checked;
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, on, label));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if on {
            p.rect_filled(rect, 3.0, PRIMARY);
            let (l, t, s) = (rect.left(), rect.top(), BOX);
            let tick = Stroke::new(2.5, Color32::WHITE);
            p.line_segment(
                [
                    Pos2::new(l + 0.22 * s, t + 0.52 * s),
                    Pos2::new(l + 0.42 * s, t + 0.72 * s),
                ],
                tick,
            );
            p.line_segment(
                [
                    Pos2::new(l + 0.42 * s, t + 0.72 * s),
                    Pos2::new(l + 0.80 * s, t + 0.28 * s),
                ],
                tick,
            );
        } else {
            p.rect(
                rect,
                3.0,
                Color32::WHITE,
                Stroke::new(1.0, Color32::from_rgb(0x76, 0x76, 0x76)),
                StrokeKind::Inside,
            );
        }
        if resp.has_focus() && crate::draw::focus_visible(ui.ctx()) {
            p.rect_stroke(
                rect.expand(2.0),
                4.0,
                Stroke::new(2.0, LINK),
                StrokeKind::Outside,
            );
        }
    }
    resp
}

/// The round toggle of a connection (`#pa-mb-track`): 3.4 by 1.75 rem, `#302d2a` when off and the
/// primary red when on, with a 1.25 rem off-white knob that sits at the end it is switched to.
pub fn switch(ui: &mut Ui, on: bool, label: &str) -> Response {
    // `width:3.4rem;height:1.75rem` is the content box: the 2 px border is outside it.
    let (rect, resp) = ui.allocate_exact_size(
        vec2(
            3.4 * REM + 2.0 * BORDER_WIDTH,
            1.75 * REM + 2.0 * BORDER_WIDTH,
        ),
        Sense::click(),
    );
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(Role::Switch, enabled, on, label));
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let radius = rect.height() / 2.0;
        let (fill, top, bottom, bottom_h) = if on {
            (PRIMARY, PRIMARY_TOP, PRIMARY_BOTTOM, 3.0)
        } else {
            (
                Color32::from_rgb(0x30, 0x2d, 0x2a),
                Color32::from_rgb(0x42, 0x3f, 0x3b),
                DEEP_INSET,
                2.0,
            )
        };
        p.rect(
            rect,
            radius,
            fill,
            Stroke::new(BORDER_WIDTH, BORDER),
            StrokeKind::Inside,
        );
        // The inset strips of a pill: short, clear of the round ends.
        let inner = rect.shrink(BORDER_WIDTH);
        let inset = radius * 0.62;
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(inner.left() + inset, inner.top()),
                Pos2::new(inner.right() - inset, inner.top() + 2.0),
            ),
            0.0,
            top,
        );
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(inner.left() + inset, inner.bottom() - bottom_h),
                Pos2::new(inner.right() - inset, inner.bottom()),
            ),
            0.0,
            bottom,
        );
        let knob = 1.25 * REM / 2.0;
        // `left:1px` off and `left:1.6rem` on, measured from inside the border.
        let left = inner.left() + if on { 1.6 * REM } else { 1.0 };
        let c = Pos2::new(left + knob, rect.center().y);
        p.circle_filled(c + vec2(0.0, 2.0), knob, Color32::from_black_alpha(90));
        p.circle_filled(c, knob, TEXT_BRIGHT);
        if resp.has_focus() && crate::draw::focus_visible(ui.ctx()) {
            p.rect_stroke(
                rect.expand(2.0),
                radius + 2.0,
                Stroke::new(2.0, LINK),
                StrokeKind::Outside,
            );
        }
    }
    resp
}

/// The level meter of a microphone row (`#pa-mb-meter`): a 0.6 rem well with the level as a bar
/// (grey, green once it is over the threshold) and the threshold as a yellow mark. `level` and
/// `threshold` are 0..=1; `lit` says whether the gate is open.
pub fn meter(ui: &mut Ui, width: f32, level: f32, threshold: f32, lit: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(
        vec2(width.max(8.0), 0.6 * REM + 2.0 * BORDER_WIDTH),
        Sense::hover(),
    );
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect(
            rect,
            0.3 * REM,
            DEEP_INSET,
            Stroke::new(BORDER_WIDTH, BORDER),
            StrokeKind::Inside,
        );
        let inner = rect.shrink(BORDER_WIDTH);
        let pct = (level.clamp(0.0, 1.0) * 100.0).round() / 100.0;
        if pct > 0.0 {
            // `overflow:hidden` on the rounded well: the bar takes the well's inner corners, both
            // on the left and, once it reaches that far, on the right.
            p.rect_filled(
                Rect::from_min_size(inner.min, vec2(inner.width() * pct, inner.height())),
                meter_fill_corners(inner.width(), inner.width() * pct),
                if lit {
                    LIVE_DARK
                } else {
                    Color32::from_rgb(0x6b, 0x72, 0x80)
                },
            );
        }
        let tx = inner.left() + inner.width() * (threshold.clamp(0.0, 1.0) * 100.0).round() / 100.0;
        p.rect_filled(
            Rect::from_min_size(Pos2::new(tx, inner.top()), vec2(2.0, inner.height())),
            0.0,
            HIGHLIGHT,
        );
    }
    resp
}

/// The corners of a meter's bar `fill` px long inside a well `well` px long: the well's inner
/// radius (its 0.3 rem less the 2 px border) on the left, and on the right as much of it as the
/// bar has grown into the well's right-hand curve.
pub(crate) fn meter_fill_corners(well: f32, fill: f32) -> egui::CornerRadius {
    let r = 0.3 * REM - BORDER_WIDTH;
    let right = (r - (well - fill)).clamp(0.0, r);
    egui::CornerRadius {
        nw: r as u8,
        sw: r as u8,
        ne: right.round() as u8,
        se: right.round() as u8,
    }
}

/// A panel's own small button (`#pa-mb button`): 0.85 rem, padding 0.3 by 0.55 rem, radius
/// 0.3 rem, 36 px tall. `on` is the muted-mic state: the darker danger red, as in the original.
pub fn mini_btn(ui: &mut Ui, label: &str, name: &str, on: bool) -> Response {
    // 7.5 and not 0.3 rem: in the original these buttons hold an emoji, whose font makes the line
    // 20 px tall, and the row stretches its plain neighbours to the same 36 px.
    compact_btn(ui, label, name, 0.85 * REM, vec2(0.55 * REM, 7.5), on)
}

/// [`mini_btn`]'s look at another type size and padding: the `⋯` of a channel row, the per-user
/// mute. Radius 0.3 rem.
pub fn compact_btn(
    ui: &mut Ui,
    label: &str,
    name: &str,
    font: f32,
    pad: egui::Vec2,
    on: bool,
) -> Response {
    let look = crate::widgets::BtnLook {
        font,
        pad,
        radius: 0.3 * REM,
        fill: if on { DANGER } else { INSET },
        hover: if on {
            crate::draw::lighten(DANGER, 0.06)
        } else {
            HOVER_FILL
        },
        text: if on {
            Color32::from_rgb(0xf6, 0xcd, 0xd4)
        } else {
            Color32::from_rgb(0xd7, 0xd5, 0xd1)
        },
        top: if on { DANGER_TOP } else { BEVEL_TOP },
        bottom: if on { DANGER_BOTTOM } else { BEVEL_BOTTOM },
    };
    let resp = crate::widgets::button_named(ui, label, name, &look, None);
    let enabled = ui.is_enabled();
    resp.widget_info(|| {
        let mut i = WidgetInfo::labeled(Role::Button, enabled, name);
        i.selected = Some(on);
        i
    });
    resp
}

/// A bordered well with the panel bevel (`#pa-mb-tree`): `border:2px`, radius 0.4 rem, `inset 0
/// 2px 0 #2c2a28, inset 0 -3px 0 #050505`, the panel's own surface colour. Painted behind `rect`;
/// the caller lays its content out inside `rect.shrink(BORDER_WIDTH + padding)`.
pub fn well(ui: &Ui, rect: Rect) {
    bevel_box(
        ui.painter(),
        rect,
        0.4 * REM,
        SURFACE,
        crate::widgets::SEPARATOR,
        BEVEL_BOTTOM,
    );
}

/// The plain control box (`border:2px solid #0a0908; inset 0 2px 0 #4a4744, inset 0 -3px 0
/// #050505`) with `fill`, for a view that lays a button out itself.
pub fn bevel(painter: &egui::Painter, rect: Rect, radius: f32, fill: Color32) {
    bevel_box(painter, rect, radius, fill, BEVEL_TOP, BEVEL_BOTTOM);
}

/// [`bevel`] with its own strip colours (the danger red of a hovered close button).
pub fn bevel_colored(
    painter: &egui::Painter,
    rect: Rect,
    radius: f32,
    fill: Color32,
    top: Color32,
    bottom: Color32,
) {
    bevel_box(painter, rect, radius, fill, top, bottom);
}

/// A plain panel button stretched over the width it is given, `height` px tall, its label centred
/// (`flex:1` or `width:100%` on a panel's own button). Radius 0.3 rem.
pub fn stretch_btn(ui: &mut Ui, label: &str, font: f32, height: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() && enabled {
            HOVER_FILL
        } else {
            INSET
        };
        bevel_box(ui.painter(), rect, 0.3 * REM, fill, BEVEL_TOP, BEVEL_BOTTOM);
        let host = crate::host::TextHost::of(ui.ctx());
        let color = if enabled {
            TEXT
        } else {
            TEXT.gamma_multiply(0.5)
        };
        let layout = host.layout(
            ui.ctx(),
            &pa_text::RichText::plain(label),
            font,
            font.round(),
            color,
            None,
            pa_text::Align::Start,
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

#[cfg(test)]
mod meter_tests {
    use super::*;

    #[test]
    fn the_bar_is_rounded_like_the_well_it_is_clipped_by() {
        // Mid-way: round on the left (the well's 6 px less its 2 px border), square on the right.
        let c = meter_fill_corners(200.0, 80.0);
        assert_eq!((c.nw, c.sw, c.ne, c.se), (4, 4, 0, 0));
        // Full: round on both ends.
        let c = meter_fill_corners(200.0, 200.0);
        assert_eq!((c.nw, c.sw, c.ne, c.se), (4, 4, 4, 4));
        // Two pixels short of the end: half-way into the right-hand curve.
        let c = meter_fill_corners(200.0, 198.0);
        assert_eq!((c.ne, c.se), (2, 2));
    }
}
