//! The painting kit of the Matrix window: the pieces of `matrixSkin.ts` and `paSkin.ts` placed into
//! rectangles the way the browser lays them out (a row is allocated at its CSS height and painted
//! at its CSS offsets). Every colour is the stylesheet's own hex; every size is a measured one.

use bevy_egui::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use pa_client_core::emoji;
use pa_client_core::kit::{self, Tone, tok};
use pa_matrix::MatrixCommand;
use pa_matrix::model::compat::avatar::{avatar_tint, initials_of};

use super::widgets::hex;
use crate::media::{MediaStore, PicState};

/// `#2c2a28`: the hairline of a list row and of a day rule.
pub const HAIR: Color32 = Color32::from_rgb(0x2c, 0x2a, 0x28);
/// `#f0eeea`: a name in a list row.
pub const NAME: Color32 = Color32::from_rgb(0xf0, 0xee, 0xea);
/// The window's measurements; the compact column changes only gutters.
#[derive(Clone, Copy, Debug)]
pub struct G {
    /// The window's content width.
    pub w: f32,
    /// Compact (`.pa-compact`): less gutter, no previews.
    pub compact: bool,
}

impl G {
    /// `section` padding: top, sides, bottom (`0.6rem 0.7rem 0.8rem`; compact `0.45rem 0.5rem 0.6rem`).
    pub fn pad(self) -> (f32, f32, f32) {
        if self.compact { (9.0, 10.0, 12.0) } else { (12.0, 14.0, 16.0) }
    }

    /// The gap between a section's children (`0.5rem`, compact `0.4rem`).
    pub fn gap(self) -> f32 {
        if self.compact { 8.0 } else { 10.0 }
    }
}

/// A `FontId` at `size` px.
pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

/// `s` at `x`, centred vertically on `cy`. Returns the width.
pub fn text(ui: &Ui, x: f32, cy: f32, s: &str, size: f32, color: Color32) -> f32 {
    emoji::paint_text(ui.painter(), x, cy, s, &font(size), color)
}

/// [`text`] slanted (`font-style: italic` of a one-style font: the browser shears the glyphs).
pub fn text_italic(ui: &Ui, x: f32, cy: f32, s: &str, size: f32, color: Color32) -> f32 {
    emoji::paint_text_italic(ui.painter(), x, cy, s, &font(size), color)
}

/// [`text`] in the browser's synthetic bold (weight 600 of a one-weight font).
pub fn bold(ui: &Ui, x: f32, cy: f32, s: &str, size: f32, color: Color32) -> f32 {
    kit::paint_bold(ui.painter(), x, cy, s, &font(size), color) + 1.0
}

/// The width of `s` at `size`.
pub fn width(ui: &Ui, s: &str, size: f32) -> f32 {
    emoji::text_width(ui.painter(), s, &font(size), tok::TEXT)
}

/// `s` with its right edge at `right`.
pub fn text_right(ui: &Ui, right: f32, cy: f32, s: &str, size: f32, color: Color32) -> f32 {
    let w = width(ui, s, size);
    text(ui, right - w, cy, s, size, color);
    w
}

/// `s` cut with `…` to fit `max` px (`text-overflow: ellipsis`).
pub fn ellipsize(ui: &Ui, s: &str, size: f32, max: f32) -> String {
    if width(ui, s, size) <= max {
        return s.to_owned();
    }
    let mut out: Vec<char> = s.chars().collect();
    while !out.is_empty() {
        out.pop();
        let cand: String = out.iter().collect::<String>() + "\u{2026}";
        if width(ui, &cand, size) <= max {
            return cand;
        }
    }
    "\u{2026}".into()
}

/// A box with the 2 px border: `fill`, rounded `radius`.
pub fn boxed(ui: &Ui, rect: Rect, fill: Color32, radius: u8) {
    ui.painter()
        .rect(rect, CornerRadius::same(radius), fill, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
}

/// A raised control surface: `boxed` plus the bevel (`inset 0 2px 0 #4a4744, inset 0 -3px 0 #050505`).
pub fn raised(ui: &Ui, rect: Rect, fill: Color32, radius: u8) {
    boxed(ui, rect, fill, radius);
    kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, radius);
}

/// An inset well (`#141312`, bevel `#2c2a28` / `#050505`).
pub fn well(ui: &Ui, rect: Rect, radius: u8) {
    boxed(ui, rect, tok::DEEP_INSET, radius);
    kit::paint_bevel(ui, rect, HAIR, tok::BEVEL_BOTTOM, radius);
}

/// The size classes of `.mx-av`.
#[derive(Clone, Copy, Debug)]
pub struct Av {
    /// The whole square.
    pub size: f32,
    /// The initials' size.
    pub font: f32,
    /// Corner radius.
    pub radius: u8,
    /// The initials sit in a `<button>`, which does not inherit the page font: the browser's sans.
    pub sans: bool,
}

impl Av {
    /// A list row: 2.1 rem, .8 rem type.
    pub const ROW: Av = Av { size: 46.0, font: 16.0, radius: 7, sans: false };
    /// The strip's own: 1.5 rem, .6 rem type, .3 rem corners.
    pub const ME: Av = Av { size: 34.0, font: 13.33, radius: 6, sans: true };
    /// The room header: 1.7 rem, .7 rem type.
    pub const HEAD: Av = Av { size: 38.0, font: 14.0, radius: 7, sans: true };
    /// The rail's squares: the same box as a row, but a button's initials (in the sans font, 16 px
    /// bold: "AL" is 21.3 px wide here and 12 in a row).
    pub const RAIL: Av = Av { size: 46.0, font: 16.0, radius: 7, sans: true };
    /// The info view: 2.6 rem, .9 rem type, .45 rem corners.
    pub const INFO: Av = Av { size: 56.0, font: 18.0, radius: 9, sans: false };
    /// The delivery gutter: 1.05 rem, .5 rem type, .25 rem corners.
    pub const TINY: Av = Av { size: 25.0, font: 10.0, radius: 5, sans: false };
    /// A mention row: 1.5 rem.
    pub const MENTION: Av = Av { size: 34.0, font: 12.0, radius: 6, sans: false };
}

/// An avatar at `rect` (top-left of the square; its size is `av.size`): the dark border, the tint
/// ring (`inset 0 0 0 2px`), the initials, and the picture over them once it has loaded.
#[allow(clippy::too_many_arguments)]
pub fn avatar(ui: &Ui, media: &mut MediaStore, out: &mut Vec<MatrixCommand>, at: Pos2, av: Av, seed: &str, label: &str, mxc: Option<&str>) {
    avatar_faded(ui, media, out, at, av, seed, label, mxc, None);
}

/// [`avatar`] at `alpha` over `bg` (an element's `opacity`, which blends the whole square at once:
/// each colour is mixed with the ground and painted opaque, so the layers do not show through
/// one another).
#[allow(clippy::too_many_arguments)]
pub fn avatar_faded(
    ui: &Ui,
    media: &mut MediaStore,
    out: &mut Vec<MatrixCommand>,
    at: Pos2,
    av: Av,
    seed: &str,
    label: &str,
    mxc: Option<&str>,
    fade: Option<(Color32, f32)>,
) {
    let mix = |c: Color32| match fade {
        Some((bg, a)) => {
            let m = |x: u8, y: u8| (y as f32 + (x as f32 - y as f32) * a).round() as u8;
            Color32::from_rgb(m(c.r(), bg.r()), m(c.g(), bg.g()), m(c.b(), bg.b()))
        }
        None => c,
    };
    let rect = Rect::from_min_size(at, Vec2::splat(av.size));
    let p = ui.painter();
    let r = av.radius;
    let ring = mix(hex(avatar_tint(seed)));
    p.rect_filled(rect, CornerRadius::same(r), mix(tok::BORDER));
    p.rect_filled(rect.shrink(2.0), CornerRadius::same(r.saturating_sub(2)), ring);
    p.rect_filled(rect.shrink(4.0), CornerRadius::same(r.saturating_sub(4)), mix(tok::DEEP_INSET));
    let initials = initials_of(label);
    let f = if av.sans { FontId::new(av.font, egui::FontFamily::Name("sans".into())) } else { font(av.font) };
    let w = emoji::text_width(p, &initials, &f, tok::TEXT) + 1.0;
    kit::paint_bold(p, rect.center().x - w / 2.0, rect.center().y - if av.sans { if av.size == 34.0 { 0.6 } else { 1.4 } } else { 0.0 }, &initials, &f, mix(tok::TEXT));
    if let Some(m) = mxc {
        media.want_avatar(m, out);
        if let Some(PicState::Ready(pic)) = media.pic(m) {
            let tint = mix(Color32::WHITE);
            p.image(pic.tex.id(), rect.shrink(2.0), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
        }
    }
}

/// What a picture that can be pressed gets under the pointer: [`kit::HOVER_WASH`] over the picture,
/// inside its 2 px border. `radius` is the outer corner radius.
pub fn hot(ui: &Ui, rect: Rect, radius: u8) {
    ui.painter().rect_filled(rect.shrink(2.0), CornerRadius::same(radius.saturating_sub(2)), kit::HOVER_WASH);
}

/// A `.pa-b` of `rect`.
pub fn button(ui: &mut Ui, rect: Rect, label: &str, tone: Tone, size: f32) -> Response {
    let look = kit::Look { size, ..kit::Look::PA_B_17 };
    // A colour emoji in a 40 px button sits a pixel under the centre egui finds (measured on the
    // strip's bell and the room header's threads and people buttons).
    let dy = if rect.height() >= 39.0 && label.chars().any(|c| emoji::has(c) && (c as u32) >= 0x1f300) { 1.0 } else { 0.0 };
    kit::button_at_look_dy(ui, rect, label, look, tone, dy)
}

/// The width of a `.pa-b` at 17 px for `label`: padding .7 rem and the border.
pub fn button_w(ui: &Ui, label: &str) -> f32 {
    width(ui, label, 17.0) + 2.0 * (14.0 + tok::BORDER_W)
}

/// `.pa-b` height: a plain line is 17 px, an emoji's taller line 20 px, plus .4 rem padding and the border.
pub fn button_h(label: &str) -> f32 {
    let line = if label.chars().any(emoji::has) { 20.0 } else { 17.0 };
    line + 2.0 * 8.0 + 2.0 * tok::BORDER_W
}

/// A dot (`border-radius: 50%`).
pub fn dot(ui: &Ui, c: Pos2, d: f32, color: Color32) {
    ui.painter().circle_filled(c, d / 2.0, color);
}

/// A full-width row of height `h` at the cursor.
pub fn row(ui: &mut Ui, w: f32, h: f32) -> Rect {
    ui.allocate_exact_size(vec2(w, h), Sense::hover()).0
}

/// A row that senses `sense`.
pub fn row_sense(ui: &mut Ui, w: f32, h: f32, sense: Sense) -> (Rect, Response) {
    ui.allocate_exact_size(vec2(w, h), sense)
}

/// The ground of a list row that can be pressed, under the pointer: `.pa-btn:hover` at six tenths
/// over the window's surface, which is how far the first native client lifts a row — a whole row
/// at the full hover colour reads as selected.
pub fn row_hot(ui: &Ui, rect: Rect) {
    let mix = |a: u8, b: u8| (f32::from(b) + (f32::from(a) - f32::from(b)) * 0.6).round() as u8;
    let (h, s) = (tok::HOVER, tok::SURFACE);
    ui.painter().rect_filled(rect, 0, Color32::from_rgb(mix(h.r(), s.r()), mix(h.g(), s.g()), mix(h.b(), s.b())));
}

/// `.grouplbl`: .72 rem, 1 px letter spacing, upper case, dim (or `color`), 15 px high.
pub fn group_label(ui: &Ui, x: f32, cy: f32, s: &str, color: Color32) {
    kit::paint_spaced(ui.painter(), x, cy, s, &font(14.4), color, 1.0);
}

/// The 1 px hairline under a list row.
pub fn hairline(ui: &Ui, rect: Rect) {
    ui.painter().rect_filled(Rect::from_min_size(pos2(rect.left(), rect.bottom() - 1.0), vec2(rect.width(), 1.0)), 0, HAIR);
}

/// A rounded badge (`.mx-badge`): `min-width 1.2 rem`, 1.2 rem high, .3 rem padding, 14 px type.
pub fn badge(ui: &Ui, right: f32, cy: f32, label: &str, hl: bool) -> f32 {
    let tw = width(ui, label, 14.0);
    let w = tw.max(24.0) + 12.0;
    let rect = Rect::from_min_size(pos2(right - w, cy - 12.0), vec2(w, 24.0));
    let (fill, ink) = if hl { (tok::PRIMARY, Color32::WHITE) } else { (tok::SEGMENT_ON, tok::MUTED) };
    ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
    if hl {
        kit::paint_bevel(ui, rect.expand(tok::BORDER_W), tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM, 14);
    }
    text(ui, rect.center().x - tw / 2.0, cy, label, 14.0, ink);
    w
}

/// Fills `rect` with `color` between two y values clipped to `clip` (a convenience for the rules).
pub fn rule_h(ui: &Ui, x0: f32, x1: f32, y: f32, h: f32, color: Color32) {
    ui.painter().rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1, y + h)), 0, color);
}

/// `.mx-subhead` in a padded section: `◀` and the title on one line over a 2 px rule (with the
/// 1 px lighter line inside it). `back_label` replaces the title with a room name's avatar line when
/// `Some`. Returns whether `◀` was pressed.
pub fn subhead(ui: &mut Ui, g: G, title: &str, _unused: Option<()>) -> bool {
    let (top, side, _) = g.pad();
    let (padx, pady, gap) = if g.compact { (9.0, 8.0, 7.0) } else { (12.0, 10.0, 10.0) };
    ui.add_space(top);
    let band = row(ui, g.w, pady * 2.0 + 40.0 + 2.0);
    let rect = Rect::from_min_max(pos2(band.left() + side, band.top()), pos2(band.right() - side, band.bottom()));
    let cy = rect.top() + pady + 20.0;
    let back = Rect::from_min_size(pos2(rect.left() + padx, rect.top() + pady), vec2(button_w(ui, "\u{25c0}"), 40.0));
    let clicked = button(ui, back, "\u{25c0}", Tone::Plain, 17.0).on_hover_text("Back").clicked();
    text(ui, back.right() + gap, cy, title, 20.0, tok::TEXT);
    rule_h(ui, rect.left(), rect.right(), rect.bottom() - 3.0, 1.0, HAIR);
    rule_h(ui, rect.left(), rect.right(), rect.bottom() - 2.0, 2.0, tok::BORDER);
    clicked
}

/// `.mx-subhead` of a view whose section has no padding (the encryption view pins it above its own
/// scroller): the whole width, `◀` and the title on one line, the 2 px rule across the bottom.
pub fn subhead_pinned(ui: &mut Ui, g: G, title: &str) -> bool {
    let (padx, pady, gap) = if g.compact { (9.0, 8.0, 7.0) } else { (12.0, 10.0, 10.0) };
    let rect = row(ui, g.w, pady * 2.0 + 40.0 + 2.0);
    let cy = rect.top() + pady + 20.0;
    let back = Rect::from_min_size(pos2(rect.left() + padx, rect.top() + pady), vec2(button_w(ui, "\u{25c0}"), 40.0));
    let clicked = button(ui, back, "\u{25c0}", Tone::Plain, 17.0).on_hover_text("Back to chats").clicked();
    text(ui, back.right() + gap, cy, title, 20.0, tok::TEXT);
    rule_h(ui, rect.left(), rect.right(), rect.bottom() - 3.0, 1.0, HAIR);
    rule_h(ui, rect.left(), rect.right(), rect.bottom() - 2.0, 2.0, tok::BORDER);
    clicked
}

/// Runs an old-style (flow-layout) view inside the section's padding. Views not yet laid out at the
/// stylesheet's offsets go through here.
pub fn legacy(ui: &mut Ui, g: G, f: impl FnOnce(&mut Ui)) {
    let (top, side, bottom) = g.pad();
    let cur = ui.cursor().top();
    let rect = Rect::from_min_max(pos2(side, cur + top), pos2(g.w - side, ui.max_rect().bottom() - bottom));
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
    inner.set_clip_rect(rect);
    f(&mut inner);
}

/// A padded section's scrolling body: the padding scrolls with the content, like the stylesheet's
/// `#pa-mx > section { padding; overflow-y: auto }`. `f` gets the scroll area's ui and the [`Sec`].
pub fn section(ui: &mut Ui, g: G, salt: &str, f: impl FnOnce(&mut Ui, Sec)) {
    let (top, side, bottom) = g.pad();
    let cur = ui.cursor().top();
    let rect = Rect::from_min_max(pos2(0.0, cur), pos2(g.w, ui.max_rect().bottom()));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
    c.set_clip_rect(rect);
    c.spacing_mut().item_spacing = Vec2::ZERO;
    kit::pa_scroll_k(&mut c, ("pa-mx-sec", salt), rect.height(), [false, false], 0.0, false, 1.5, |ui| {
        ui.add_space(top);
        let iw = ui.available_width();
        f(ui, Sec { side, iw, gap: g.gap() });
        ui.add_space(bottom);
    });
    ui.allocate_rect(rect, Sense::hover());
}

/// The geometry inside [`section`].
#[derive(Clone, Copy)]
pub struct Sec {
    /// Side padding.
    pub side: f32,
    /// The scroll area's width.
    pub iw: f32,
    /// The gap between children.
    pub gap: f32,
}

impl Sec {
    /// The content width.
    pub fn w(self) -> f32 {
        self.iw - 2.0 * self.side
    }

    /// A child of height `h`, inset by the padding; a gap follows when `gap`.
    pub fn row(self, ui: &mut Ui, h: f32, gap: bool) -> Rect {
        let r = row(ui, self.iw, h);
        if gap {
            ui.add_space(self.gap);
        }
        Rect::from_min_size(pos2(r.left() + self.side, r.top()), vec2(self.w(), h))
    }

    /// The full-width `◀` button of a section's first line (43 px).
    pub fn back(self, ui: &mut Ui) -> bool {
        let r = self.row(ui, 43.0, true);
        button(ui, r, "\u{25c0}", Tone::Plain, 17.0).on_hover_text("Back").clicked()
    }

    /// A `.pa-input`; `autofocus` takes the focus when nothing has it (the field a view opens on).
    pub fn input(self, ui: &mut Ui, id: &str, text: &mut String, hint: &str, autofocus: bool, gap: bool) -> Response {
        let r = self.row(ui, 39.0, gap);
        input(ui, r, id, text, hint, false, autofocus)
    }

    /// A `.grouplbl` (margin 14 above, 5 below the label, plus the section gap after).
    pub fn label(self, ui: &mut Ui, s: &str, color: Color32) {
        ui.add_space(14.0);
        let r = row(ui, self.iw, 15.0);
        group_label(ui, r.left() + self.side + 3.0, r.center().y, s, color);
        ui.add_space(5.0 + self.gap);
    }

    /// Wrapped text of `size` px and `line` px lines.
    pub fn text(self, ui: &mut Ui, s: &str, size: f32, line: f32, color: Color32, gap: bool) {
        let lines = kit::wrap_words(ui.painter(), s, &font(size), self.w());
        let r = row(ui, self.iw, lines.len() as f32 * line);
        for (i, l) in lines.iter().enumerate() {
            text(ui, r.left() + self.side, r.top() + line / 2.0 + line * i as f32, l, size, color);
        }
        if gap {
            ui.add_space(self.gap);
        }
    }
}

/// `.pa-input` in `rect`, with the browser's focus ring when focused.
pub fn input(ui: &mut Ui, rect: Rect, id: &str, text: &mut String, hint: &str, password: bool, autofocus: bool) -> Response {
    field(ui, rect, id, text, hint, password, true, autofocus)
}

/// [`input`] that may be read-only (`readonly`: the same box, text that cannot be typed into).
#[allow(clippy::too_many_arguments)]
pub fn field(ui: &mut Ui, rect: Rect, id: &str, text: &mut String, hint: &str, password: bool, editable: bool, autofocus: bool) -> Response {
    let r = kit::pa_input_id(ui, rect, Some(egui::Id::new(("pa-mx-in", id))), text, hint, password, editable, 512);
    if autofocus {
        // Once per opening of the view: the browser focuses the field its view opens on.
        let key = egui::Id::new(("pa-mx-af", id));
        let seen = ui.ctx().data(|d| d.get_temp::<f64>(key));
        let t = ui.input(|i| i.time);
        if seen.is_none_or(|s| t - s > 0.5) {
            r.request_focus();
            ui.ctx().request_repaint();
        }
        ui.ctx().data_mut(|d| d.insert_temp(key, t));
    }
    // The memory's answer, not `Response::has_focus`, which also wants the OS window focused.
    if ui.memory(|m| m.focused()) == Some(r.id) {
        let p = ui.painter();
        p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(tok::BORDER_W, Color32::from_rgb(16, 16, 16)), StrokeKind::Inside);
        p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.0, Color32::WHITE), StrokeKind::Outside);
    }
    r
}
