//! The controls of the editor's side panels (`#pa-chars`, `#pa-c-import`), laid out the way the
//! browser lays them out: a flex row that wraps, items centred on their line, a `gap` on both
//! axes and an item that may push itself to the end (`margin-left: auto`). Every size is the
//! original's box (`rust/target/ui-compare/electron/editor-*.boxes.txt`), so a row wraps where the
//! original's wraps.
//!
//! Presentation only: nothing here knows what a control does.

use pa_client_core::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2};
use pa_client_core::emoji;
use pa_client_core::kit::{self, Look, Tone, tok};

/// `margin: .5rem 0` between two blocks.
pub const BLOCK_GAP: f32 = 10.0;

/// One item of a wrapping row.
#[derive(Clone, Copy)]
pub struct Item {
    pub w: f32,
    pub h: f32,
    /// `margin-left: auto`: the line's spare room goes in front of this item.
    pub right: bool,
    /// A fixed margin in front of the item, on top of the gap.
    pub ml: f32,
}

impl Item {
    pub fn new(w: f32, h: f32) -> Item {
        Item { w, h, right: false, ml: 0.0 }
    }
    pub fn right(mut self) -> Item {
        self.right = true;
        self
    }
    pub fn ml(mut self, ml: f32) -> Item {
        self.ml = ml;
        self
    }
}

/// Where a wrapping flex row puts its items: `width` wide, items centred on their line, `gap`
/// between them in both directions. Returns each item's rect (relative to `origin`) and the
/// row's height.
pub fn flow(origin: Pos2, width: f32, gap: Vec2, items: &[Item]) -> (Vec<Rect>, f32) {
    let mut lines: Vec<Vec<usize>> = vec![Vec::new()];
    let mut x = 0.0;
    for (i, it) in items.iter().enumerate() {
        let empty = lines.last().is_some_and(Vec::is_empty);
        let lead = if empty { 0.0 } else { gap.x } + it.ml;
        if !empty && x + lead + it.w > width + 0.01 {
            lines.push(Vec::new());
            x = it.ml + it.w;
        } else {
            x += lead + it.w;
        }
        lines.last_mut().expect("a line").push(i);
    }
    let mut rects = vec![Rect::NOTHING; items.len()];
    let mut y = 0.0;
    for (n, line) in lines.iter().enumerate() {
        let lh = line.iter().map(|&i| items[i].h).fold(0.0, f32::max);
        let used: f32 = line
            .iter()
            .enumerate()
            .map(|(k, &i)| items[i].w + items[i].ml + if k > 0 { gap.x } else { 0.0 })
            .sum();
        let mut spare = (width - used).max(0.0);
        let mut x = 0.0;
        for (k, &i) in line.iter().enumerate() {
            let it = items[i];
            if k > 0 {
                x += gap.x;
            }
            if it.right && spare > 0.0 {
                x += spare;
                spare = 0.0;
            }
            x += it.ml;
            let top = y + (lh - it.h) / 2.0;
            rects[i] = Rect::from_min_size(origin + vec2(x, top), vec2(it.w, it.h));
            x += it.w;
        }
        y += lh;
        if n + 1 < lines.len() {
            y += gap.y;
        }
    }
    (rects, y)
}

/// Reserves a wrapping row across the available width and returns its items' rects.
pub fn row(ui: &mut Ui, gap: f32, items: &[Item]) -> Vec<Rect> {
    let w = ui.available_width();
    let origin = ui.cursor().min;
    let (rects, h) = flow(origin, w, vec2(gap, gap), items);
    ui.allocate_exact_size(vec2(w, h), Sense::hover());
    rects
}

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

/// The width of `text` set in the panel's face.
pub fn tw(ui: &Ui, text: &str, size: f32) -> f32 {
    emoji::text_width(ui.painter(), text, &font(size), tok::TEXT)
}

/// A line of text, left edge at `rect.left`, centred on the rect.
pub fn label(ui: &Ui, rect: Rect, text: &str, size: f32, color: Color32) {
    emoji::paint_text(ui.painter(), rect.left(), rect.center().y, text, &font(size), color);
}

/// A label's item: as wide as its text and as high as its type.
pub fn label_item(ui: &Ui, text: &str, size: f32) -> Item {
    Item::new(tw(ui, text, size), size)
}

/// `#pa-chars button`: the box of one, from its type size, padding and the line its glyphs need.
pub fn button_item(ui: &Ui, text: &str, size: f32, pad: Vec2, line: f32) -> Item {
    Item::new(tw(ui, text, size) + 2.0 * pad.x + 2.0 * tok::BORDER_W, line + 2.0 * pad.y + 2.0 * tok::BORDER_W)
}

/// A button with its text centred, `on` for the red one. 40 % opacity when disabled
/// (`button:disabled { opacity: .4 }`: `add_enabled_ui` fades to .5, the rest is taken here).
pub fn button(ui: &mut Ui, rect: Rect, text: &str, size: f32, on: bool, enabled: bool) -> Response {
    button_dy(ui, rect, text, size, on, enabled, 0.0)
}

/// [`button`] with the label `dy` lower: a line box made taller by a fallback face's glyph sits the
/// label a pixel under the centre (the tool buttons, whose icons come from another font).
pub fn button_dy(ui: &mut Ui, rect: Rect, text: &str, size: f32, on: bool, enabled: bool, dy: f32) -> Response {
    let look = Look { size, radius: tok::BUTTON_RADIUS, ..Look::SMALL };
    let tone = if on { Tone::Primary } else { Tone::Plain };
    ui.add_enabled_ui(enabled, |ui| {
        if !enabled {
            ui.multiply_opacity(0.8);
        }
        kit::button_at_look_dy(ui, rect, text, look, tone, dy)
    })
    .inner
}

/// The one-colour field of the panel: inset surface, 2 px border, bevel, 7 px corners. The text
/// sits `pad` in from the border and is moved up a pixel like the browser's, which centres the
/// line in a box one pixel taller than egui's.
#[allow(clippy::too_many_arguments)]
pub fn field(ui: &mut Ui, rect: Rect, id: egui::Id, text: &mut String, hint: &str, size: f32, pad: Vec2, limit: usize) -> Response {
    ui.painter().rect(
        rect,
        CornerRadius::same(tok::BUTTON_RADIUS),
        tok::INSET,
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Inside,
    );
    kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, tok::BUTTON_RADIUS);
    let inner = Rect::from_min_max(
        rect.min + vec2(tok::BORDER_W + pad.x, tok::BORDER_W + pad.y),
        rect.max - vec2(tok::BORDER_W + pad.x, tok::BORDER_W + pad.y),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.visuals_mut().override_text_color = Some(tok::TEXT);
    let r = child.add(
        egui::TextEdit::singleline(text)
            .id(id)
            .font(font(size))
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .char_limit(limit)
            .desired_width(inner.width()),
    );
    if text.is_empty() && !hint.is_empty() {
        ui.painter().text(
            pos2(inner.left(), inner.center().y + 1.0),
            Align2::LEFT_CENTER,
            hint,
            font(size),
            Color32::from_rgb(0x75, 0x75, 0x75),
        );
    }
    r
}

/// `<select>`: the field's look with the browser's chevron at the right. Returns the chosen value.
pub fn select(ui: &mut Ui, rect: Rect, id: egui::Id, shown: &str, options: &[(String, String)]) -> Option<String> {
    let resp = ui.interact(rect, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, shown));
    ui.painter().rect(
        rect,
        CornerRadius::same(tok::BUTTON_RADIUS),
        kit::fill_for(&resp, tok::INSET),
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Inside,
    );
    kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, tok::BUTTON_RADIUS);
    emoji::paint_text(ui.painter(), rect.left() + 18.0, rect.center().y, shown, &font(20.0), tok::TEXT);
    // The browser's chevron, as the coverage measured off the original (0..255 of the text colour
    // over the field), one pixel at a time: 10 x 7, its left edge 14.5 px from the right edge and its
    // top 3 px above the middle. Two 2 px strokes were a pixel wider and a stop bolder.
    const CHEVRON: [[u8; 10]; 7] = [
        [0, 114, 24, 0, 0, 0, 0, 24, 112, 0],
        [104, 255, 219, 25, 0, 0, 25, 219, 255, 102],
        [24, 221, 255, 219, 24, 24, 219, 255, 219, 24],
        [0, 28, 220, 255, 221, 221, 255, 220, 25, 0],
        [0, 0, 29, 221, 255, 255, 220, 28, 0, 0],
        [0, 0, 0, 28, 226, 221, 28, 0, 0, 0],
        [0, 0, 0, 0, 34, 29, 0, 0, 0, 0],
    ];
    let (x0, y0) = ((rect.right() - 14.5).floor() + 1.0, (rect.center().y - 3.0).round());
    for (j, row) in CHEVRON.iter().enumerate() {
        for (i, a) in row.iter().enumerate() {
            if *a > 0 {
                let r = Rect::from_min_size(pos2(x0 + i as f32, y0 + j as f32), vec2(1.0, 1.0));
                kit::pixel_rect(ui.painter(), r, Color32::from_rgba_unmultiplied(0xf1, 0xef, 0xec, *a));
            }
        }
    }
    let mut chosen = None;
    egui::Popup::menu(&resp).show(|ui| {
        for (value, text) in options {
            if ui.selectable_label(text == shown, text).clicked() {
                chosen = Some(value.clone());
            }
        }
    });
    chosen
}

/// The space the markup leaves between a checkbox and its words (`<input> Rest`).
pub fn space_w(ui: &Ui, size: f32) -> f32 {
    tw(ui, "a a", size) - tw(ui, "aa", size)
}

/// A checkbox beside its words, in the box of a `label.sizelabel` (the browser's 13 px box with
/// its 4 px / 3 px margins, then a space, then the text).
pub fn check_item_sized(ui: &Ui, text: &str, size: f32) -> Item {
    Item::new(4.0 + 13.0 + 3.0 + space_w(ui, size) + tw(ui, text, size), if size > 15.0 { 20.0 } else { 19.0 })
}

pub fn check_item(ui: &Ui, text: &str) -> Item {
    check_item_sized(ui, text, 20.0)
}

/// Draws that label: the box, then the words in `color`. Returns whether the box was toggled.
pub fn check_sized(ui: &mut Ui, rect: Rect, text: &str, on: &mut bool, size: f32, color: Color32) -> bool {
    check_sized_dy(ui, rect, text, on, size, color, 0.0, 0.0)
}

/// `check_sized` with the box and the label each moved down by whole pixels: where a row's own
/// line box puts them in the original (the editor's `Onion` switch sits beside taller buttons).
#[allow(clippy::too_many_arguments)]
pub fn check_sized_dy(ui: &mut Ui, rect: Rect, text: &str, on: &mut bool, size: f32, color: Color32, box_dy: f32, label_dy: f32) -> bool {
    let b = Rect::from_min_size(pos2(rect.left() + 4.0, rect.center().y - 7.5 + box_dy), vec2(13.0, 13.0));
    let before = *on;
    kit::chrome_checkbox(ui, b, on);
    let x = rect.left() + 20.0 + space_w(ui, size);
    label(ui, Rect::from_min_max(pos2(x, rect.top() + label_dy), pos2(rect.right(), rect.bottom() + label_dy)), text, size, color);
    *on != before
}

pub fn check(ui: &mut Ui, rect: Rect, text: &str, on: &mut bool) -> bool {
    check_sized(ui, rect, text, on, 20.0, tok::MUTED)
}

/// Fills the corners of `rect` that a `radius` leaves outside the curve, in `color` (the ground
/// behind the box), so a chequered background can be painted square and still round off.
pub fn round_off(painter: &egui::Painter, rect: Rect, radius: f32, color: Color32) {
    let steps = 8;
    for (corner, sx, sy) in [
        (rect.left_top(), 1.0, 1.0),
        (rect.right_top(), -1.0, 1.0),
        (rect.right_bottom(), -1.0, -1.0),
        (rect.left_bottom(), 1.0, -1.0),
    ] {
        let centre = corner + vec2(sx * radius, sy * radius);
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(corner, color);
        for k in 0..=steps {
            let a = std::f32::consts::FRAC_PI_2 * k as f32 / steps as f32;
            // From the point on one edge to the point on the other, round the centre.
            let p = centre + vec2(-sx * radius * a.cos(), -sy * radius * a.sin());
            mesh.colored_vertex(p, color);
        }
        for k in 0..steps {
            mesh.add_triangle(0, k + 1, k + 2);
        }
        painter.add(egui::Shape::mesh(mesh));
    }
}

/// A box with a chequered ground (`repeating-conic-gradient(#262422 0% 25%, #201e1c 0% 50%)`,
/// tiles of two squares of `sq`, starting at the padding box), a 2 px border and `radius` corners.
/// `ground` is what lies behind the box, which the corners show.
pub fn checker_box(painter: &egui::Painter, rect: Rect, sq: f32, radius: f32, ground: Color32) {
    super::gfx::checker(painter, rect, rect.min + vec2(tok::BORDER_W, tok::BORDER_W), sq);
    if radius > 0.0 {
        round_off(painter, rect, radius, ground);
    }
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius as u8),
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Inside,
    );
}

/// `input[type=color]`: a 2 px border box on the panel's own ground with the browser's swatch in
/// it (4 px in on the sides, 6 px at the top and bottom, a 1 px grey frame). Returns whether the
/// colour changed; a click opens a picker.
pub fn color_input(ui: &mut Ui, rect: Rect, rgb: &mut [u8; 3]) -> bool {
    let resp = ui.interact(rect, ui.id().with("pa-c-color"), Sense::click());
    let p = ui.painter();
    p.rect_stroke(rect, 0.0, Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
    let sw = Rect::from_min_max(rect.min + vec2(4.0, 6.0), rect.max - vec2(4.0, 6.0));
    p.rect_filled(sw, 0.0, Color32::from_rgb(0x77, 0x77, 0x77));
    p.rect_filled(sw.shrink(1.0), 0.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
    let mut changed = false;
    egui::Popup::from_toggle_button_response(&resp).show(|ui| {
        let mut c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        if egui::color_picker::color_picker_color32(ui, &mut c, egui::color_picker::Alpha::Opaque) {
            *rgb = [c.r(), c.g(), c.b()];
            changed = true;
        }
    });
    changed
}

/// A `.pa-panel` fixed at a corner of the window: border-box `outer_w` wide, as tall as its
/// content up to `max_outer_h`, 18 px of padding (`top` at the head: the first row's own margin is
/// part of it), the content scrolling beside the original's 10 px bar. It opens at the top.
#[allow(clippy::too_many_arguments)]
pub fn side_panel(
    ctx: &egui::Context,
    id: &str,
    anchor: Align2,
    off: Vec2,
    outer_w: f32,
    max_outer_h: f32,
    top: f32,
    body: impl FnOnce(&mut Ui),
) {
    let inner_w = outer_w - 2.0 * tok::BORDER_W;
    let max_inner = max_outer_h - 2.0 * tok::BORDER_W;
    // Not drawn on the previous frame = it was closed, and the original hides a closed panel with
    // `display: none`, which forgets its scroll position.
    let seen_key = egui::Id::new(("pa-side-seen", id));
    let frame_nr = ctx.cumulative_frame_nr();
    let reopened = ctx.data(|d| d.get_temp::<u64>(seen_key)).is_none_or(|last| frame_nr > last + 1);
    ctx.data_mut(|d| d.insert_temp(seen_key, frame_nr));
    egui::Area::new(egui::Id::new(("pa-side", id)))
        .order(egui::Order::Middle)
        .anchor(anchor, off)
        .show(ctx, |ui| {
            let r = kit::panel_frame().show(ui, |ui| {
                ui.set_width(inner_w);
                ui.set_max_height(max_inner);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let saved = ui.style().clone();
                let (_, bar) = kit::pa_scroll_bar(ui, ("pa-side-body", id), max_inner, [false, true], 0.0, reopened, |ui| {
                    *ui.style_mut() = (*saved).clone();
                    let w = ui.available_width();
                    egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 18,
                            right: 18,
                            top: top as i8,
                            bottom: 18,
                        })
                        .show(ui, |ui| {
                            ui.set_width(w - 36.0);
                            body(ui);
                        });
                });
                bar
            });
            kit::paint_bevel(ui, r.response.rect, tok::PANEL_BEVEL_TOP, tok::PANEL_BEVEL_BOTTOM, tok::PANEL_RADIUS);
            // The panel's bevel lies under the track in the original: 2 px at the top, 3 at the bottom.
            if let Some(bar) = r.inner {
                let p = ui.painter();
                p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width(), 2.0)), 0, tok::DEEP_INSET);
                p.rect_filled(Rect::from_min_max(pos2(bar.left(), bar.bottom() - 3.0), bar.max), 0, tok::DEEP_INSET);
            }
        });
}
