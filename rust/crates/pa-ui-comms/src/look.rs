//! The controls of the Audio popover and the Mumble window, painted into rectangles the way the
//! original's stylesheet lays them out (`AudioSettingsUI.ts`, `MumbleUI.ts`): a `<select>`, an
//! `accent-color` range and checkbox, the head switch, and the dimming of a `.off` block. Every
//! colour is the stylesheet's own hex.

use pa_client_core::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use pa_client_core::emoji;
use pa_client_core::kit::{self, tok};

/// `#d7d5d1`: the colour of a button's label.
pub const BTN_TEXT: Color32 = Color32::from_rgb(0xd7, 0xd5, 0xd1);
/// `#f6cdd4`: the label of a lit (`.on`) button.
pub const BTN_ON_TEXT: Color32 = Color32::from_rgb(0xf6, 0xcd, 0xd4);

/// How a block is drawn: `#pa-mb-sub.off` is `opacity: .4; filter: grayscale(.4)` over the panel,
/// which is applied to every colour of it (so overlapping shapes do not show through each other).
#[derive(Clone, Copy, Default)]
pub struct Pen {
    pub off: bool,
}

impl Pen {
    pub fn c(self, c: Color32) -> Color32 {
        if !self.off {
            return c;
        }
        self.faded(c, 0.4)
    }

    /// The same grayscale(.4) with the block at `alpha` (a disabled control inside it is .2).
    pub fn faded(self, c: Color32, alpha: f32) -> Color32 {
        if !self.off {
            return c;
        }
        let (r, g, b) = (f32::from(c.r()), f32::from(c.g()), f32::from(c.b()));
        let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let bg = tok::SURFACE;
        let mix = |v: f32, bg: u8| -> u8 { ((v * 0.6 + l * 0.4) * alpha + f32::from(bg) * (1.0 - alpha)).round().clamp(0.0, 255.0) as u8 };
        Color32::from_rgb(mix(r, bg.r()), mix(g, bg.g()), mix(b, bg.b()))
    }

    /// A tint for an emoji picture, which cannot be mixed: it fades to the same share.
    pub fn tint(self, c: Color32) -> Color32 {
        if self.off { c.gamma_multiply(0.4) } else { c }
    }
}

/// `text` at `x`, vertically centred on `cy`. Returns the width.
pub fn text(ui: &Ui, x: f32, cy: f32, s: &str, size: f32, color: Color32) -> f32 {
    emoji::paint_text(ui.painter(), x, cy, s, &FontId::proportional(size), color)
}

/// [`text`] with its colour emoji at `alpha` (an element under `opacity`).
pub fn text_dim(ui: &Ui, x: f32, cy: f32, s: &str, size: f32, color: Color32, alpha: f32) -> f32 {
    emoji::paint_text_dim(ui.painter(), x, cy, s, &FontId::proportional(size), color, alpha)
}

/// The width `s` takes at `size`.
pub fn width(ui: &Ui, s: &str, size: f32) -> f32 {
    emoji::text_width(ui.painter(), s, &FontId::proportional(size), tok::TEXT)
}

/// `text` right-aligned to `right`.
pub fn text_right(ui: &Ui, right: f32, cy: f32, s: &str, size: f32, color: Color32) -> f32 {
    let w = width(ui, s, size);
    text(ui, right - w, cy, s, size, color);
    w
}

/// A button of `rect`: `#pa-mb button` (inset surface, 2 px border, bevel, `#d7d5d1` label at
/// `size`) or, lit, the danger look. `radius` is .3 rem.
#[allow(clippy::too_many_arguments)]
pub fn button(ui: &mut Ui, pen: Pen, rect: Rect, label: &str, size: f32, lit: bool, radius: u8, id: &str) -> Response {
    let resp = ui.interact(rect, ui.id().with(("look-button", id)), if pen.off { Sense::hover() } else { Sense::click() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, !pen.off, label));
    let (fill, top, bottom, ink) = if lit {
        (tok::DANGER, tok::DANGER_TOP, tok::DANGER_BOTTOM, BTN_ON_TEXT)
    } else {
        (tok::INSET, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, BTN_TEXT)
    };
    ui.painter().rect(rect, CornerRadius::same(radius), pen.c(kit::fill_for(&resp, fill)), Stroke::new(tok::BORDER_W, pen.c(tok::BORDER)), StrokeKind::Inside);
    kit::paint_bevel(ui, rect, pen.c(top), pen.c(bottom), radius);
    let font = FontId::proportional(size);
    let tw = emoji::text_width(ui.painter(), label, &font, ink);
    let alpha = if pen.off { 0.4 } else { 1.0 };
    emoji::paint_text_dim(ui.painter(), (rect.center().x - tw / 2.0).round(), rect.center().y, label, &font, pen.c(ink), alpha);
    resp
}

/// [`button`] without the hit area: what a hidden-until-hovered control paints.
pub fn button_paint(ui: &Ui, pen: Pen, rect: Rect, label: &str, size: f32, radius: u8) {
    button_paint_fill(ui, pen, rect, label, size, radius, tok::INSET);
}

/// [`button_paint`] on `fill` — the caller senses the press and hands in `kit::fill_for` of it.
pub fn button_paint_fill(ui: &Ui, pen: Pen, rect: Rect, label: &str, size: f32, radius: u8, fill: Color32) {
    ui.painter().rect(rect, CornerRadius::same(radius), pen.c(fill), Stroke::new(tok::BORDER_W, pen.c(tok::BORDER)), StrokeKind::Inside);
    kit::paint_bevel(ui, rect, pen.c(tok::BEVEL_TOP), pen.c(tok::BEVEL_BOTTOM), radius);
    let font = FontId::proportional(size);
    let tw = emoji::text_width(ui.painter(), label, &font, BTN_TEXT);
    emoji::paint_text(ui.painter(), (rect.center().x - tw / 2.0).round(), rect.center().y, label, &font, pen.c(BTN_TEXT));
}

/// The width of a `#pa-mb button` for `label`: padding .55 rem and a 2 px border.
pub fn button_width(ui: &Ui, label: &str, size: f32, pad: f32) -> f32 {
    width(ui, label, size) + 2.0 * (pad + tok::BORDER_W)
}

/// The browser's chevron at the right of a `<select>`.
fn chevron(ui: &Ui, pen: Pen, c: Pos2) {
    let st = Stroke::new(2.0, pen.c(tok::TEXT));
    ui.painter().line_segment([c + vec2(-4.0, -2.0), c + vec2(0.0, 2.0)], st);
    ui.painter().line_segment([c + vec2(0.0, 2.0), c + vec2(4.0, -2.0)], st);
}

/// A `<select>`: inset surface, 2 px border, .35 rem corners, a 2 px top bevel, the label and the
/// chevron. `options` are `(value, label)`; the one that was chosen is returned. `enabled` false
/// is `:disabled` (half faded).
#[allow(clippy::too_many_arguments)]
pub fn select(
    ui: &mut Ui,
    pen: Pen,
    rect: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    shown: &str,
    size: f32,
    text_x: f32,
    options: &[(String, String)],
    enabled: bool,
) -> Option<String> {
    select_ex(ui, pen, rect, id, shown, size, text_x, options, enabled, true)
}

/// [`select`]; `bevel` false leaves out the 2 px top highlight (the per-user volume select, whose
/// stylesheet rule has none).
#[allow(clippy::too_many_arguments)]
pub fn select_ex(
    ui: &mut Ui,
    pen: Pen,
    rect: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    shown: &str,
    size: f32,
    text_x: f32,
    options: &[(String, String)],
    enabled: bool,
    bevel: bool,
) -> Option<String> {
    let resp = ui.interact(rect, ui.id().with(("look-select", id)), if enabled && !pen.off { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, enabled, shown));
    let in_off = pen.off;
    let pen = Pen { off: pen.off || !enabled };
    let fade = |c: Color32| match (enabled, in_off) {
        (true, _) => pen.c(c),
        (false, false) => half(c),
        (false, true) => Pen { off: true }.faded(c, 0.2),
    };
    ui.painter().rect(rect, CornerRadius::same(7), fade(kit::fill_for(&resp, tok::INSET)), Stroke::new(tok::BORDER_W, fade(tok::BORDER)), StrokeKind::Inside);
    if bevel {
        kit::paint_bevel(ui, rect, fade(tok::BEVEL_TOP), fade(tok::INSET), 7);
    }
    let ink = fade(tok::TEXT);
    text(ui, rect.left() + text_x, rect.center().y, shown, size, ink);
    chevron_at(ui, enabled, in_off, pen, rect);
    let mut chosen = None;
    if enabled && !pen.off {
        egui::Popup::menu(&resp).width(rect.width()).show(|ui| {
            for (value, label) in options {
                if ui.selectable_label(label == shown, label).clicked() {
                    chosen = Some(value.clone());
                }
            }
        });
    }
    chosen
}

fn chevron_at(ui: &Ui, enabled: bool, in_off: bool, pen: Pen, rect: Rect) {
    let c = pos2(rect.right() - 10.0, rect.center().y + 0.5);
    if enabled {
        chevron(ui, pen, c);
    } else {
        let st = Stroke::new(2.0, if in_off { Pen { off: true }.faded(tok::TEXT, 0.2) } else { half(tok::TEXT) });
        ui.painter().line_segment([c + vec2(-4.0, -2.0), c + vec2(0.0, 2.0)], st);
        ui.painter().line_segment([c + vec2(0.0, 2.0), c + vec2(4.0, -2.0)], st);
    }
}

/// `opacity: .5` over the panel (`select:disabled`).
pub fn half(c: Color32) -> Color32 {
    let bg = tok::SURFACE;
    let mix = |a: u8, b: u8| ((f32::from(a) + f32::from(b)) / 2.0).round() as u8;
    Color32::from_rgb(mix(c.r(), bg.r()), mix(c.g(), bg.g()), mix(c.b(), bg.b()))
}

/// An `<input type=range>` with `accent-color: #c51a1b`: a 6 px track (the accent up to the thumb,
/// `#efefef` after it) and a 16 px round thumb. `rect` is the 16 px high box; `value` runs 0..1.
pub fn range(ui: &mut Ui, pen: Pen, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug, value: &mut f32) -> Response {
    let mut resp = ui.interact(
        rect,
        ui.id().with(("look-range", id)),
        if pen.off { Sense::hover() } else { Sense::click_and_drag() },
    );
    if !pen.off {
        kit::hand(&resp);
    }
    // Chrome's track is 7.42 px high on a pixel boundary (six solid rows and a 71 % row each side)
    // and runs 1 px in from the box at both ends; the thumb is 14 px.
    let rect = Rect::from_min_max(rect.min + vec2(1.0, 0.0), rect.max - vec2(1.0, 0.0));
    let travel = rect.width() - 14.0;
    if !pen.off
        && let Some(pos) = resp.interact_pointer_pos()
        && (resp.dragged() || resp.clicked())
    {
        *value = ((pos.x - rect.left() - 7.0) / travel).clamp(0.0, 1.0);
        resp.mark_changed();
    }
    let cx = rect.left() + 7.0 + travel * *value;
    let y = rect.center().y.round();
    let track = |x0: f32, x1: f32, c: Color32| {
        let c = pen.c(c);
        let rim = Color32::from_rgb(
            (f32::from(c.r()) * 0.71 + f32::from(tok::SURFACE.r()) * 0.29).round() as u8,
            (f32::from(c.g()) * 0.71 + f32::from(tok::SURFACE.g()) * 0.29).round() as u8,
            (f32::from(c.b()) * 0.71 + f32::from(tok::SURFACE.b()) * 0.29).round() as u8,
        );
        ui.painter().rect_filled(Rect::from_min_max(pos2(x0, y - 3.0), pos2(x1, y + 3.0)), 0, c);
        for dy in [-4.0, 3.0] {
            ui.painter().rect_filled(Rect::from_min_max(pos2(x0 + 1.5, y + dy), pos2(x1 - 1.5, y + dy + 1.0)), 0, rim);
        }
    };
    track(rect.left(), cx, tok::PRIMARY);
    track(cx, rect.right(), Color32::from_rgb(0xef, 0xef, 0xef));
    ui.painter().circle_filled(pos2(cx, y), 7.35, pen.c(tok::PRIMARY));
    resp
}

/// An `<input type=checkbox>` with the accent: 19 px (.95 rem), white with a grey edge, the accent
/// and a white tick when checked.
pub fn checkbox(ui: &mut Ui, pen: Pen, rect: Rect, on: &mut bool) -> Response {
    let resp = ui.interact(rect, ui.id().with(("look-check", rect.min.x as i32, rect.min.y as i32)), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let p = ui.painter();
    if *on {
        p.rect_filled(rect, CornerRadius::same(3), pen.c(tok::PRIMARY));
        let c = rect.center();
        let k = rect.width() / 13.0;
        let pts = vec![c + vec2(-3.6, 0.2) * k, c + vec2(-1.2, 2.8) * k, c + vec2(3.8, -2.8) * k];
        p.add(egui::Shape::line(pts, Stroke::new(1.8 * k, pen.c(Color32::WHITE))));
    } else {
        p.rect(
            rect,
            CornerRadius::same(3),
            pen.c(Color32::WHITE),
            Stroke::new(1.0, pen.c(Color32::from_rgb(0x76, 0x76, 0x76))),
            StrokeKind::Inside,
        );
    }
    resp
}

/// `#pa-mb-track`: the head's switch, 72 x 39. Off is `#302d2a`, on the accent.
pub fn switch(ui: &mut Ui, rect: Rect, on: bool) -> Response {
    let resp = ui.interact(rect, ui.id().with("look-switch"), Sense::click());
    let (fill, top, bottom, depth) = if on {
        (tok::PRIMARY, tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM, 3.0)
    } else {
        (Color32::from_rgb(0x30, 0x2d, 0x2a), Color32::from_rgb(0x42, 0x3f, 0x3b), Color32::from_rgb(0x14, 0x13, 0x12), 2.0)
    };
    let _ = depth;
    ui.painter().rect(rect, CornerRadius::same(20), kit::fill_for(&resp, fill), Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
    kit::paint_bevel(ui, rect, top, bottom, 20);
    let r = 12.5;
    let cx = if on { rect.left() + tok::BORDER_W + 32.0 + r } else { rect.left() + tok::BORDER_W + 1.0 + r };
    let c = pos2(cx, rect.center().y);
    // box-shadow: 0 2px 3px rgba(0,0,0,.5)
    ui.painter().circle_filled(c + vec2(0.0, 2.0), r + 1.0, Color32::from_black_alpha(46));
    ui.painter().circle_filled(c, r, Color32::from_rgb(0xf5, 0xf3, 0xf0));
    resp
}

/// The red slash of an icon that is off: `left -12%; top 44%; width 124%; height .16em`, turned
/// -24 degrees, on a 1 px shadow of `rgba(0,0,0,.55)`. `rect` is the icon's box.
pub fn slash(ui: &Ui, rect: Rect, size: f32, color: Color32) {
    let w = rect.width() * 1.24;
    let h = 0.16 * size;
    let centre = pos2(rect.left() - 0.12 * rect.width() + w / 2.0, rect.top() + 0.44 * rect.height() + h / 2.0);
    let a = (-24.0f32).to_radians();
    let (s, c) = a.sin_cos();
    let quad = |grow: f32, col: Color32| {
        let (hw, hh) = (w / 2.0 + grow, h / 2.0 + grow);
        let pts: Vec<Pos2> = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)]
            .iter()
            .map(|(x, y)| centre + Vec2::new(x * c - y * s, x * s + y * c))
            .collect();
        ui.painter().add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
    };
    quad(1.0, Color32::from_black_alpha(140));
    quad(0.0, color);
}
