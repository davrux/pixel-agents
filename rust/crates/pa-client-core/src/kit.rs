//! The house look for every surface: the tokens of AGENTS.md § "UI — one look for all chrome",
//! the font, and the widgets every panel is built from (`.pa-btn`, `.pa-panel` + head/body/close,
//! `.pa-b` primary/danger, `.pa-seg`, `.pa-chip`, `.pa-menurow`, `.pa-list-row`).
//!
//! **Reuse these; never hand-roll a colour or a frame.** A panel that needs something new adds it
//! here, so the look stays one look. Colours are the CSS tokens verbatim, so a canvas tint or a
//! sprite tint names the same hex as its CSS counterpart did.
//!
//! **What can be pressed says so under the pointer, the same way in every menu.** Two halves:
//! the cursor is decided here for all of them ([`HandCursor`] — nothing sets the hand per
//! control), and a surface that is pressed paints [`fill_for`] of its resting fill instead of the
//! fill itself; a picture gets [`HOVER_WASH`]. Where the original's stylesheet names a hover of
//! its own (a menu row's `#37342f`, a quote's blue bar), that stays. A hand-painted control that
//! forgets `fill_for` still gets the hand, which is the half that cannot be forgotten.

use bevy_egui::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Response, RichText,
    Sense, Shadow, Stroke, TextStyle, Ui, Vec2, WidgetText,
};

/// The tokens (uponu.com's palette), exactly as AGENTS.md lists them.
pub mod tok {
    use super::Color32;
    pub const SURFACE: Color32 = Color32::from_rgb(0x1c, 0x1a, 0x19);
    pub const RAISED: Color32 = Color32::from_rgb(0x24, 0x22, 0x20);
    pub const INSET: Color32 = Color32::from_rgb(0x26, 0x24, 0x22);
    pub const DEEP_INSET: Color32 = Color32::from_rgb(0x14, 0x13, 0x12);
    pub const SEGMENT_ON: Color32 = Color32::from_rgb(0x37, 0x34, 0x2f);
    pub const BORDER: Color32 = Color32::from_rgb(0x0a, 0x09, 0x08);
    pub const BORDER_W: f32 = 2.0;
    pub const BEVEL_TOP: Color32 = Color32::from_rgb(0x4a, 0x47, 0x44);
    pub const BEVEL_BOTTOM: Color32 = Color32::from_rgb(0x05, 0x05, 0x05);
    pub const PANEL_BEVEL_TOP: Color32 = Color32::from_rgb(0x29, 0x27, 0x25);
    pub const PANEL_BEVEL_BOTTOM: Color32 = Color32::from_rgb(0x03, 0x03, 0x03);
    pub const TEXT: Color32 = Color32::from_rgb(0xf1, 0xef, 0xec);
    pub const TEXT_BRIGHT: Color32 = Color32::from_rgb(0xf5, 0xf3, 0xf0);
    pub const MUTED: Color32 = Color32::from_rgb(0xad, 0xb0, 0xb2);
    pub const DIM: Color32 = Color32::from_rgb(0x81, 0x85, 0x86);
    pub const LINK: Color32 = Color32::from_rgb(0x49, 0x98, 0xc0);
    pub const PRIMARY: Color32 = Color32::from_rgb(0xc5, 0x1a, 0x1b);
    pub const PRIMARY_TOP: Color32 = Color32::from_rgb(0xe2, 0x58, 0x5a);
    pub const PRIMARY_BOTTOM: Color32 = Color32::from_rgb(0x5c, 0x0f, 0x10);
    pub const DANGER: Color32 = Color32::from_rgb(0x7c, 0x26, 0x34);
    pub const DANGER_TOP: Color32 = Color32::from_rgb(0xb3, 0x4a, 0x5a);
    pub const DANGER_BOTTOM: Color32 = Color32::from_rgb(0x45, 0x11, 0x1a);
    pub const WARN: Color32 = Color32::from_rgb(0xa8, 0x6a, 0x2e);
    pub const LIVE: Color32 = Color32::from_rgb(0x7f, 0xbf, 0x6a);
    pub const LIVE_DARK: Color32 = Color32::from_rgb(0x5a, 0xa3, 0x48);
    pub const HIGHLIGHT: Color32 = Color32::from_rgb(0xe7, 0xda, 0x00);
    /// 1rem at the default browser size.
    /// The original's `--pa-ui-px`: ONE size for every rem of the chrome (client/index.html).
    pub const REM: f32 = 20.0;
    /// `.pa-b` and the HUD buttons, 0.35 rem.
    pub const BUTTON_RADIUS: u8 = 7;
    /// `.pa-btn` of the top bar, 0.45 rem.
    pub const BAR_RADIUS: u8 = 9;
    /// Panels, 0.6 rem.
    pub const PANEL_RADIUS: u8 = 12;
    /// `.pa-btn:hover` and `.pa-hudbtn:hover`.
    pub const HOVER: Color32 = Color32::from_rgb(0x2e, 0x2b, 0x28);
    /// `.pa-btn.pa-update:hover`: the primary red under the pointer.
    pub const PRIMARY_HOVER: Color32 = Color32::from_rgb(0xd4, 0x20, 0x21);
    /// The caret of a bar button (`.pa-btn .caret`).
    pub const CARET: Color32 = Color32::from_rgb(0x7f, 0x85, 0x9c);
}

const FS_PIXEL_SANS: &[u8] = include_bytes!("../../pa-client/assets/fonts/FSPixelSansUnicode-Regular.ttf");
/// Noto Sans Symbols (text presentation, OFL — `LICENSE-symbols.txt`): the chrome's icons that
/// neither FS Pixel Sans nor egui's own fonts carry (✕ ⚙ ✎ ● ☐ …), which a browser found in the
/// system fonts. The same two files the native template ships.
const SYMBOLS: &[u8] = include_bytes!("../../pa-client/assets/fonts/NotoSansSymbols-Text.ttf");
const SYMBOLS2: &[u8] = include_bytes!("../../pa-client/assets/fonts/NotoSansSymbols2-Text.ttf");

/// Noto Sans Mono (OFL): what Chromium resolves `monospace` to on the reference machine (advance
/// exactly 0.6 em, where Hack's is 0.602), used where a `<code>` is compared glyph for glyph.
const NOTO_MONO: &[u8] = include_bytes!("../../pa-client/assets/fonts/NotoSansMono-Regular.ttf");

/// Install the font and the style on a context. Call once per context.
/// The fill of a control while the pointer is over it. ONE rule for every button, row and chip,
/// which is what makes a menu feel like the next one: the two resting surfaces go to
/// `.pa-btn:hover`, the primary red to its own hover red, and any other fill a sixteenth of the
/// way to white (the danger red, a wide button's `#292725`).
pub fn hover_fill(fill: Color32) -> Color32 {
    if fill == tok::INSET || fill == tok::RAISED {
        tok::HOVER
    } else if fill == tok::PRIMARY {
        tok::PRIMARY_HOVER
    } else {
        let up = |c: u8| (f32::from(c) + (255.0 - f32::from(c)) * 0.06).round() as u8;
        Color32::from_rgb(up(fill.r()), up(fill.g()), up(fill.b()))
    }
}

/// `fill`, or its [`hover_fill`] while `resp` is under the pointer and may be pressed.
pub fn fill_for(resp: &Response, fill: Color32) -> Color32 {
    if resp.hovered() && resp.enabled() && resp.sense.senses_click() { hover_fill(fill) } else { fill }
}

/// What a picture that can be pressed (an avatar, a thumbnail) gets under the pointer: a tenth of
/// white laid over it. A photograph needs a little more than the sixteenth [`hover_fill`] gives a
/// flat surface before the change can be seen at all.
pub const HOVER_WASH: Color32 = Color32::from_rgba_premultiplied(26, 26, 26, 26);

fn plain_surfaces() -> egui::Id {
    egui::Id::new("pa-kit/plain-surfaces")
}

/// Says that `resp` senses a click without being a control: a popover's own ground that keeps a
/// click from reaching what is under it, a scrollbar's track. It keeps the arrow cursor (see
/// [`HandCursor`]). Three kinds need no call: a surface as large as the window (recognised by
/// size), anything that senses a drag as well (a window body, a canvas), and egui's own areas.
pub fn no_hand(resp: &Response) {
    let id = resp.id;
    resp.ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<egui::Id>>(plain_surfaces()).push(id));
}

/// `cursor: pointer` for everything that can be pressed, decided in ONE place: once a pass has
/// ended, the widget under the pointer gets the hand if it senses a click AND NOTHING ELSE, is
/// enabled and is not a plain surface ([`no_hand`]). A cursor some widget chose itself (the text
/// caret of a field, a resize arrow) is left alone. It was a call per control before, in two of
/// some four hundred places, which is how a row or a picture ends up pressable under an arrow.
///
/// What senses a drag as well is not a button by default — a window body that swallows what is
/// pressed on it, a paint canvas, a scrollbar's handle — so a slider, which is one, asks for the
/// hand itself ([`hand`]). And every egui `Area` senses a click on its own ground so that it can
/// come to the front; that ground is recognised by its id, or every panel would be one large
/// button.
struct HandCursor;

/// The hand for a control that senses a drag as well as a click (a slider): [`HandCursor`] leaves
/// those alone, because most of them are surfaces.
pub fn hand(resp: &Response) {
    if resp.hovered() && resp.enabled() {
        resp.ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

impl egui::Plugin for HandCursor {
    fn debug_name(&self) -> &'static str {
        "pa-hand-cursor"
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        // Taken every pass, so the list is only ever as long as one pass's surfaces.
        let plain = ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<Vec<egui::Id>>(plain_surfaces())));
        if output.platform_output.cursor_icon != egui::CursorIcon::Default {
            return;
        }
        let screen = ctx.content_rect();
        let hovered: Vec<egui::Id> = ctx.interaction_snapshot(|s| s.hovered.iter().copied().collect());
        let pressable = hovered.into_iter().filter(|id| !plain.contains(id)).filter_map(|id| ctx.read_response(id)).any(|r| {
            let backdrop = r.interact_rect.width() >= screen.width() && r.interact_rect.height() >= screen.height();
            // `Area::show` names its own ground `<layer id>/"move"`.
            let area_ground = r.id == r.layer_id.id.with("move");
            r.enabled() && r.sense.senses_click() && !r.sense.senses_drag() && !backdrop && !area_ground
        });
        if pressable {
            output.platform_output.cursor_icon = egui::CursorIcon::PointingHand;
        }
    }
}

pub fn install(ctx: &egui::Context) {
    ctx.add_plugin(HandCursor);
    let mut fonts = FontDefinitions::default();
    fonts
        .font_data
        .insert("fs-pixel-sans".into(), FontData::from_static(FS_PIXEL_SANS).into());
    fonts
        .font_data
        .insert("noto-symbols".into(), FontData::from_static(SYMBOLS).into());
    fonts
        .font_data
        .insert("noto-symbols2".into(), FontData::from_static(SYMBOLS2).into());
    // FS Pixel Sans first; egui's bundled fonts stay behind it for emoji, the symbol fonts last
    // for what nothing else has.
    for fam in [FontFamily::Proportional, FontFamily::Monospace] {
        let list = fonts.families.entry(fam).or_default();
        list.insert(0, "fs-pixel-sans".into());
        list.push("noto-symbols".into());
        list.push("noto-symbols2".into());
    }
    // The browser's `code`/monospace: Hack (DejaVu Sans Mono's close relative, bundled with egui).
    fonts
        .families
        .insert(FontFamily::Name("code".into()), vec!["Hack".into()]);
    fonts
        .font_data
        .insert("noto-mono".into(), FontData::from_static(NOTO_MONO).into());
    fonts
        .families
        .insert(FontFamily::Name("mono".into()), vec!["noto-mono".into(), "Hack".into()]);
    // The browser's own sans, for the one thing the original leaves unstyled: a native `<input>`.
    // egui's bundled Ubuntu is the nearest face this binary carries.
    fonts.families.insert(FontFamily::Name("sans".into()), vec!["Ubuntu-Light".into()]);
    ctx.set_fonts(fonts);

    let mut style = (*ctx.global_style()).clone();
    style.text_styles = [
        // The browser's default is 1 rem = 20 px for body text, 0.8 rem for a hint, 0.85 rem for a
        // `.pa-b` (measured 18 px in the original's boxes), 1.3 rem for a heading.
        (TextStyle::Small, FontId::proportional(16.0)),
        (TextStyle::Body, FontId::proportional(20.0)),
        (TextStyle::Button, FontId::proportional(18.0)),
        (TextStyle::Heading, FontId::proportional(26.0)),
        (TextStyle::Monospace, FontId::monospace(17.0)),
    ]
    .into();
    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.override_text_color = Some(tok::TEXT);
    v.panel_fill = tok::SURFACE;
    v.window_fill = tok::SURFACE;
    v.window_stroke = Stroke::new(tok::BORDER_W, tok::BORDER);
    v.window_corner_radius = CornerRadius::same(tok::PANEL_RADIUS);
    v.window_shadow = Shadow {
        offset: [0, 12],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(140),
    };
    v.extreme_bg_color = tok::DEEP_INSET;
    v.faint_bg_color = tok::INSET;
    v.hyperlink_color = tok::LINK;
    v.selection.bg_fill = tok::PRIMARY;
    v.selection.stroke = Stroke::new(1.0, tok::TEXT_BRIGHT);
    for (w, fill) in [
        (&mut v.widgets.inactive, tok::RAISED),
        (&mut v.widgets.hovered, tok::SEGMENT_ON),
        (&mut v.widgets.active, tok::SEGMENT_ON),
        (&mut v.widgets.open, tok::SEGMENT_ON),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(tok::BORDER_W, tok::BORDER);
        w.fg_stroke = Stroke::new(1.0, tok::TEXT);
        w.corner_radius = CornerRadius::same(tok::BUTTON_RADIUS);
    }
    v.widgets.noninteractive.bg_fill = tok::SURFACE;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, tok::BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, tok::TEXT);
    style.spacing.item_spacing = Vec2::new(6.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.window_margin = Margin::same(0);
    // The original's scroll areas never dim their edges.
    style.spacing.scroll.fade.strength = 0.0;
    // Both themes get the house look: there is no light mode.
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}

/// The bevel of a control: `inset 0 2px 0 <top>, inset 0 -3px 0 <bottom>`, painted over a rect.
///
/// CSS clips an inset shadow to the padding box WITH its rounded corners, so each band follows the
/// curve: a band is the inner rounded rectangle minus a copy of it shifted by the band's width. It
/// is painted here row by row (a row is 1 px, so that is exact for a pixel-snapped box), which is
/// what a straight line with square ends could not do — those left a notch at every corner.
pub fn paint_bevel(ui: &Ui, rect: egui::Rect, top: Color32, bottom: Color32, radius: u8) {
    ui.painter().extend(bevel_shapes(rect, top, bottom, radius));
}

/// [`paint_bevel`] as shapes, for a bevel that must sit UNDER what is painted after it (a CSS
/// inset shadow paints below the box's content).
pub fn bevel_shapes(rect: egui::Rect, top: Color32, bottom: Color32, radius: u8) -> Vec<egui::Shape> {
    let mut out: Vec<egui::Shape> = Vec::new();
    let sink = std::cell::RefCell::new(&mut out);
    let r = rect.shrink(tok::BORDER_W);
    let rad = (radius as f32 - tok::BORDER_W).max(0.0);
    // The horizontal extent of the rounded inner rectangle at height `y`, if `y` is inside it.
    let span = |y: f32| -> Option<(f32, f32)> {
        if y < r.top() || y > r.bottom() {
            return None;
        }
        let d = if y < r.top() + rad {
            r.top() + rad - y
        } else if y > r.bottom() - rad {
            y - (r.bottom() - rad)
        } else {
            0.0
        };
        let off = rad - (rad * rad - d * d).max(0.0).sqrt();
        Some((r.left() + off, r.right() - off))
    };
    let band = |color: Color32, shift: f32, from_top: bool| {
        let rows = (rad + shift).ceil() as i32 + 1;
        for k in 0..rows {
            let yc = if from_top { r.top() + k as f32 + 0.5 } else { r.bottom() - k as f32 - 0.5 };
            let Some((l, rr)) = span(yc) else { continue };
            let row = |x0: f32, x1: f32| {
                if x1 - x0 > 0.01 {
                    let y0 = yc - 0.5;
                    sink.borrow_mut().push(egui::Shape::rect_filled(egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y0 + 1.0)), 0, color));
                }
            };
            // `inset 0 2px 0` paints where the box shifted DOWN by 2 px no longer covers.
            match span(if from_top { yc - shift } else { yc + shift }) {
                None => row(l, rr),
                Some((sl, sr)) => {
                    row(l, sl);
                    row(sr, rr);
                }
            }
        }
    };
    band(top, 2.0, true);
    band(bottom, 3.0, false);
    out
}

/// The kinds of `.pa-b`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tone {
    #[default]
    Plain,
    /// Primary actions AND "on" toggle states.
    Primary,
    /// Destructive — deliberately darker than primary.
    Danger,
}

/// `.pa-b`: the house button.
pub fn button(ui: &mut Ui, label: impl Into<WidgetText>, tone: Tone) -> Response {
    button_sized(ui, label, tone, false)
}

/// `.pa-b.wide`: full width.
pub fn button_wide(ui: &mut Ui, label: impl Into<WidgetText>, tone: Tone) -> Response {
    button_sized(ui, label, tone, true)
}

fn button_sized(ui: &mut Ui, label: impl Into<WidgetText>, tone: Tone, wide: bool) -> Response {
    let (fill, top, bottom) = match tone {
        Tone::Plain => (tok::RAISED, tok::BEVEL_TOP, tok::BEVEL_BOTTOM),
        Tone::Primary => (tok::PRIMARY, tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM),
        Tone::Danger => (tok::DANGER, tok::DANGER_TOP, tok::DANGER_BOTTOM),
    };
    // The ground is painted here rather than by the button, into a slot reserved under its label:
    // egui does not let a button with a fill of its own follow the pointer.
    let ground = ui.painter().add(egui::Shape::Noop);
    let mut b = egui::Button::new(label.into().color(tok::TEXT_BRIGHT))
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS));
    if wide {
        b = b.min_size(Vec2::new(ui.available_width(), 0.0));
    }
    let r = ui.add(b);
    ui.painter().set(
        ground,
        egui::epaint::RectShape::new(
            r.rect,
            CornerRadius::same(tok::BUTTON_RADIUS),
            fill_for(&r, fill),
            Stroke::new(tok::BORDER_W, tok::BORDER),
            egui::StrokeKind::Inside,
        ),
    );
    paint_bevel(ui, r.rect, top, bottom, tok::BUTTON_RADIUS);
    r
}

/// A toggle drawn as a `.pa-b` that is primary while on.
pub fn toggle(ui: &mut Ui, on: &mut bool, label: impl Into<WidgetText>) -> Response {
    let mut r = button(ui, label, if *on { Tone::Primary } else { Tone::Plain });
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r
}

/// `.pa-seg`: a segmented control; returns true when the selection changed.
pub fn segmented<T: PartialEq + Clone>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(tok::DEEP_INSET)
        .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
        .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (v, label) in options {
                    let on = *value == *v;
                    let r = ui.add(
                        egui::Button::new(RichText::new(*label).color(if on { tok::TEXT_BRIGHT } else { tok::MUTED }))
                            .fill(if on { tok::SEGMENT_ON } else { Color32::TRANSPARENT })
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS - 2)),
                    );
                    if r.clicked() && !on {
                        *value = v.clone();
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// `.pa-chip`: a small rounded label, optionally live-green (status only, never a button).
pub fn chip(ui: &mut Ui, text: &str, live: bool) -> Response {
    Frame::new()
        .fill(if live { tok::LIVE_DARK } else { tok::INSET })
        .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(tok::TEXT_BRIGHT))
        })
        .response
}

/// `.pa-menurow`: a full-width clickable row in a menu, with an optional right-hand hint.
pub fn menu_row(ui: &mut Ui, label: &str, hint: Option<&str>) -> Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(tok::BUTTON_RADIUS), tok::SEGMENT_ON);
    }
    let p = ui.painter();
    p.text(
        rect.left_center() + Vec2::new(10.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(15.0),
        tok::TEXT,
    );
    if let Some(h) = hint {
        p.text(
            rect.right_center() - Vec2::new(10.0, 0.0),
            egui::Align2::RIGHT_CENTER,
            h,
            FontId::proportional(13.0),
            tok::DIM,
        );
    }
    resp
}

/// `.pa-list-row`: a row of a list that only shows something. It senses no click, so it neither
/// lights up nor turns the cursor into a hand — a row that does nothing when pressed must not
/// look as if it did.
pub fn list_row(ui: &mut Ui, selected: bool, add: impl FnOnce(&mut Ui)) -> Response {
    list_row_sense(ui, selected, Sense::hover(), add)
}

/// `.pa-list-row` that is pressed as a whole: the row is the button.
pub fn list_row_button(ui: &mut Ui, selected: bool, add: impl FnOnce(&mut Ui)) -> Response {
    list_row_sense(ui, selected, Sense::click(), add)
}

fn list_row_sense(ui: &mut Ui, selected: bool, sense: Sense, add: impl FnOnce(&mut Ui)) -> Response {
    let fill = if selected { tok::SEGMENT_ON } else { tok::INSET };
    // Painted into a slot under the content once the row's size is known, so it can follow the pointer.
    let ground = ui.painter().add(egui::Shape::Noop);
    let fr = Frame::new()
        .stroke(Stroke::new(tok::BORDER_W, Color32::TRANSPARENT))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    let resp = fr.response.interact(sense);
    ui.painter().set(
        ground,
        egui::epaint::RectShape::new(
            resp.rect,
            CornerRadius::same(tok::BUTTON_RADIUS),
            if selected { fill } else { fill_for(&resp, fill) },
            Stroke::new(tok::BORDER_W, tok::BORDER),
            egui::StrokeKind::Inside,
        ),
    );
    resp
}

/// The frame of a `.pa-panel`: surface, 2 px border, panel radius and bevel, drop shadow.
pub fn panel_frame() -> Frame {
    Frame::new()
        .fill(tok::SURFACE)
        .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
        .corner_radius(CornerRadius::same(tok::PANEL_RADIUS))
        .shadow(Shadow {
            offset: [0, 12],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(140),
        })
        .inner_margin(Margin::same(0))
}

/// The frame of an inset area inside a panel (lists, logs).
pub fn inset_frame() -> Frame {
    Frame::new()
        .fill(tok::DEEP_INSET)
        .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
        .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
        .inner_margin(Margin::same(6))
}

/// A `.pa-panel` window with `.pa-head` (title + `.pa-x`) and `.pa-body`. Returns whether it is
/// still open (the close button clears `open`). `id` must be unique per panel.
pub fn panel(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    open: &mut bool,
    default_pos: egui::Pos2,
    width: f32,
    body: impl FnOnce(&mut Ui),
) {
    if !*open {
        return;
    }
    let mut close = false;
    egui::Window::new(title)
        .id(egui::Id::new(id))
        .title_bar(false)
        .resizable(false)
        .default_pos(default_pos)
        .frame(panel_frame())
        .show(ctx, |ui| {
            ui.set_width(width);
            let head = Frame::new().inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(16.0).color(tok::TEXT_BRIGHT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if close_button(ui).clicked() {
                            close = true;
                        }
                    });
                });
            });
            let r = head.response.rect;
            ui.painter().line_segment(
                [r.left_bottom(), r.right_bottom()],
                Stroke::new(tok::BORDER_W, tok::BORDER),
            );
            Frame::new().inner_margin(Margin::same(12)).show(ui, body);
            paint_bevel(
                ui,
                ui.min_rect(),
                tok::PANEL_BEVEL_TOP,
                tok::PANEL_BEVEL_BOTTOM,
                tok::PANEL_RADIUS,
            );
        });
    if close {
        *open = false;
    }
}

/// `.pa-x`: a panel's close button.
pub fn close_button(ui: &mut Ui) -> Response {
    close_button_sized(ui, Vec2::splat(1.7 * tok::REM))
}

/// `.pa-x`: the ✕ chip of a panel head, the chat box and the online list — inset surface, border,
/// bevel, `#d7d9da` glyph (`#f5f3f0` and a lighter surface on hover). 1.7 rem square unless a
/// row stretches it.
pub fn close_button_sized(ui: &mut Ui, size: Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    ui.painter().rect(
        rect,
        CornerRadius::same(tok::BUTTON_RADIUS),
        if hovered { tok::HOVER } else { tok::INSET },
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Inside,
    );
    paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, tok::BUTTON_RADIUS);
    let font = FontId::proportional(tok::REM);
    let color = if hovered { tok::TEXT_BRIGHT } else { Color32::from_rgb(0xd7, 0xd9, 0xda) };
    let w = crate::emoji::text_width(ui.painter(), "\u{2715}", &font, color);
    crate::emoji::paint_text(ui.painter(), rect.center().x - w / 2.0, rect.center().y, "\u{2715}", &font, color);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "\u{2715}"));
    resp.on_hover_text("Close")
}


// --- the original's popovers, row for row ---------------------------------------------------------

/// Top of a popover, below the menu bar (3.7 rem).
pub const POPOVER_TOP: f32 = 3.7 * tok::REM;
/// A popover's content width (24 rem; the 2 px borders come on top).
pub const POPOVER_W: f32 = 24.0 * tok::REM;
/// The close chip of a panel head is 1.7 rem of CONTENT plus its 2 px border: 38 px.
pub const PANEL_X: f32 = 1.7 * tok::REM + 2.0 * tok::BORDER_W;

/// How much of its neighbour's colour a pixel beside a stem takes in the browser's synthetic bold:
/// Skia grows an outline by `size * k / 2` on each side, `k` going from 1/24 at 9 px to 1/32 at
/// 36 px (0.45 px at the 26 px of a title, 0.26 at 13 px).
pub fn bold_edge(size: f32) -> f32 {
    let t = ((size - 9.0) / 27.0).clamp(0.0, 1.0);
    size * (1.0 / 24.0 + t * (1.0 / 32.0 - 1.0 / 24.0)) / 2.0
}

/// Text with the browser's synthetic bold: the original asks for weight 600 of a font that only has
/// a regular face, so Chromium (Skia's fake bold) grows every outline by about 0.45 px on EVERY
/// side — measured at 8x on three titles: a stem gains a half-covered pixel left and right, and
/// the top and bottom rows of a letter gain one too. Text is painted on whole pixels here, so the
/// growth is the glyphs once at full strength plus four copies one pixel left, right, up and down
/// at [`bold_edge`]. Returns the width.
pub fn paint_bold(painter: &egui::Painter, x: f32, cy: f32, text: &str, font: &FontId, color: Color32) -> f32 {
    // The right edge takes less than the left (the original's glyph is grown about 0.1 px to the
    // left of its centre).
    if font.size >= 24.0 {
        // The 26 px titles: measured against the original the one-pixel double strike still scores
        // better than the grown outline (their glyphs sit on fractional positions per character
        // in the browser, which whole-pixel text cannot follow).
        crate::emoji::paint_text(painter, x + 1.0, cy, text, font, color);
        return crate::emoji::paint_text(painter, x, cy, text, font, color);
    }
    let e = bold_edge(font.size);
    for (dx, dy, k) in [(-1.0, 0.0, e), (1.0, 0.0, e * 0.55), (0.0, -1.0, e), (0.0, 1.0, e)] {
        crate::emoji::paint_text(painter, x + dx, cy + dy, text, font, color.gamma_multiply(k));
    }
    crate::emoji::paint_text(painter, x, cy, text, font, color)
}

/// The extra advance Chromium's synthetic bold gives every glyph of an `h4` at 26 px: measured on the
/// original's boxes, which are 0.31 px per character wider than the plain advances egui lays out
/// ("Settings" 67.4 against 65.0, "Zone settings \u{2014} uponu" 182.6 against 176.3, "Time Clock" 81.8 against 78.8).
pub const HEAD_TRACK: f32 = 0.31;

/// [`paint_bold`] with `extra` px added after every character. Returns the width.
pub fn paint_bold_tracked(painter: &egui::Painter, x: f32, cy: f32, text: &str, font: &FontId, color: Color32, extra: f32) -> f32 {
    crate::emoji::record_text(painter, x, cy, text, font);
    let mut prefix = String::new();
    for (i, ch) in text.chars().enumerate() {
        let off = crate::emoji::text_width(painter, &prefix, font, color) + extra * i as f32;
        paint_bold(painter, x + off, cy, &ch.to_string(), font, color);
        prefix.push(ch);
    }
    crate::emoji::text_width(painter, text, font, color) + extra * text.chars().count() as f32
}

/// A bold label (`h4`, `.pa-whoami .name`): allocates the text's size and paints it with [`paint_bold`].
pub fn bold_label(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    let font = FontId::proportional(size);
    let w = crate::emoji::text_width(ui.painter(), text, &font, color) + 1.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, (size * 1.15).round()), Sense::hover());
    paint_bold(ui.painter(), rect.left(), rect.center().y, text, &font, color);
    resp
}

/// The `.pa-x` of a panel head: 38 px square.
pub fn panel_close_button(ui: &mut Ui) -> Response {
    close_button_sized(ui, Vec2::splat(PANEL_X))
}

/// `.pa-head`: padding .75 / .85 / .65 rem, the h4 title at 1.3 rem, the close chip, a 2 px rule
/// under it with a 1 px lighter line above that. `inner_w` is the width the head covers (a panel
/// whose scrollbar is showing is 10 px narrower there).
pub fn pa_head(ui: &mut Ui, title: &str, close: &mut bool, close_tip: Option<&str>, inner_w: f32) {
    let top = 0.75 * tok::REM;
    let bottom = 0.65 * tok::REM;
    let side = 0.85 * tok::REM;
    let h = top + PANEL_X + bottom;
    let (rect, head_resp) = ui.allocate_exact_size(Vec2::new(inner_w, h + tok::BORDER_W), Sense::hover());
    head_resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, title));
    let p = ui.painter();
    let row_cy = rect.top() + top + PANEL_X / 2.0;
    paint_bold_tracked(p, rect.left() + side - 1.0, row_cy, title, &FontId::proportional(1.3 * tok::REM), tok::TEXT_BRIGHT, HEAD_TRACK);
    p.hline(rect.x_range(), rect.top() + h - 0.5, Stroke::new(1.0, Color32::from_rgb(0x2c, 0x2a, 0x28)));
    p.rect_filled(
        egui::Rect::from_min_size(egui::pos2(rect.left(), rect.top() + h), Vec2::new(rect.width(), tok::BORDER_W)),
        0,
        tok::BORDER,
    );
    let x_rect = egui::Rect::from_min_size(
        egui::pos2(rect.right() - side - PANEL_X, rect.top() + top),
        Vec2::splat(PANEL_X),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(x_rect));
    let mut b = panel_close_button(&mut child);
    if let Some(t) = close_tip {
        b = b.on_hover_text(t);
    }
    if b.clicked() {
        *close = true;
    }
}

/// A `.pa-panel` popover hanging under the menu bar, exactly as the original lays it out: 24 rem
/// wide, at 3.7 rem from the top and .75 rem from its side, as tall as its content up to the window
/// less 4.7 rem, the head fixed and the body scrolling beside a 10 px bar whose track also runs
/// behind the head. Clears `open` when its close chip is pressed.
pub fn popover(ctx: &egui::Context, id: &str, title: &str, right: bool, open: &mut bool, body: impl FnOnce(&mut Ui)) {
    popover_pad(ctx, id, title, right, open, 0.85 * tok::REM, body)
}

/// [`popover`] with its own top padding (`.pa-body` is .85 rem; Settings overrides it to 10 px).
pub fn popover_pad(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    right: bool,
    open: &mut bool,
    pad_top: f32,
    body: impl FnOnce(&mut Ui),
) {
    if !*open {
        return;
    }
    let screen = ctx.content_rect();
    let width = POPOVER_W.min(screen.width() * 0.94 - 2.0 * tok::BORDER_W).max(20.0 * tok::REM);
    let (anchor, off) = if right {
        (egui::Align2::RIGHT_TOP, Vec2::new(-0.75 * tok::REM, POPOVER_TOP))
    } else {
        (egui::Align2::LEFT_TOP, Vec2::new(0.75 * tok::REM, POPOVER_TOP))
    };
    let max_inner = (screen.height() - 4.7 * tok::REM).max(120.0);
    let overflow_key = egui::Id::new(("pa-popover-overflow", id));
    let overflowing = ctx.data(|d| d.get_temp::<bool>(overflow_key)).unwrap_or(false);
    // A popover that was not drawn last frame was closed (the original hides it with display:none,
    // which throws the scroll position away), so it opens at the top.
    let seen_key = egui::Id::new(("pa-popover-seen", id));
    let frame_nr = ctx.cumulative_frame_nr();
    let reopened = ctx.data(|d| d.get_temp::<u64>(seen_key)).is_none_or(|last| frame_nr > last + 1);
    ctx.data_mut(|d| d.insert_temp(seen_key, frame_nr));
    let head_w = if overflowing { width - SCROLLBAR_W } else { width };
    let mut close = false;
    egui::Area::new(egui::Id::new(("pa-popover", id)))
        .order(egui::Order::Middle)
        .anchor(anchor, off)
        .show(ctx, |ui| {
            // The bevel is a slot reserved UNDER the content (an inset shadow paints below it),
            // filled once the panel's rectangle is known.
            let mut prep = panel_frame().begin(ui);
            let bevel_slot = ui.painter().add(egui::Shape::Noop);
            let bar = {
                let ui = &mut prep.content_ui;
                ui.set_width(width);
                ui.set_max_height(max_inner);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                pa_head(ui, title, &mut close, None, head_w);
                let head_h = ui.min_rect().height();
                let saved = ui.style().clone();
                let (out, bar) = pa_scroll_bar(
                    ui,
                    ("pa-popover-body", id),
                    (max_inner - head_h).max(60.0),
                    [false, true],
                    head_h,
                    reopened,
                    |ui| {
                        *ui.style_mut() = (*saved).clone();
                        let inner_w = ui.available_width();
                        egui::Frame::new()
                            .inner_margin(Margin {
                                left: (0.9 * tok::REM) as i8,
                                right: (0.9 * tok::REM) as i8,
                                top: pad_top as i8,
                                bottom: tok::REM as i8,
                            })
                            .show(ui, |ui| {
                                ui.set_width(inner_w - 1.8 * tok::REM);
                                body(ui);
                            });
                    },
                );
                let inner_overflow = out.content_size.y > out.inner_rect.height() + 0.5;
                ui.ctx().data_mut(|d| d.insert_temp(overflow_key, inner_overflow));
                bar
            };
            let panel_rect = prep.end(ui).rect;
            ui.painter().set(bevel_slot, egui::Shape::Vec(bevel_shapes(panel_rect, tok::PANEL_BEVEL_TOP, tok::PANEL_BEVEL_BOTTOM, tok::PANEL_RADIUS)));
            // `.pa-head` paints over the bevel's two top rows (they read as the panel colour), so
            // those rows are put back under the head, following the corner curve.
            head_over_bevel(ui, panel_rect, if overflowing { Some(head_w) } else { None });
            // The panel's inset bevel lies UNDER its children in the original, so the track
            // (which is a child) covers it: 2 px at the top, 3 at the bottom.
            if let Some(bar) = bar {
                let p = ui.painter();
                p.rect_filled(egui::Rect::from_min_size(bar.min, Vec2::new(bar.width(), 2.0)), 0, tok::DEEP_INSET);
                p.rect_filled(
                    egui::Rect::from_min_max(egui::pos2(bar.left(), bar.bottom() - 3.0), bar.max),
                    0,
                    tok::DEEP_INSET,
                );
            }
        });
    if close {
        *open = false;
    }
}

/// Puts the panel colour back over the bevel's two top rows where `.pa-head` covers them. `head_w`
/// is the head's width when it is narrower than the panel (a scrollbar beside it).
pub fn head_over_bevel(ui: &Ui, panel: egui::Rect, head_w: Option<f32>) {
    let inner = panel.shrink(tok::BORDER_W);
    let rad = tok::PANEL_RADIUS as f32 - tok::BORDER_W;
    let right = head_w.map_or(inner.right(), |w| inner.left() + w);
    for k in 0..2 {
        let d = rad - (k as f32 + 0.5);
        let off = rad - (rad * rad - d * d).max(0.0).sqrt();
        let x1 = if head_w.is_some() { right } else { right - off };
        ui.painter().rect_filled(
            egui::Rect::from_min_max(egui::pos2(inner.left() + off, inner.top() + k as f32), egui::pos2(x1, inner.top() + k as f32 + 1.0)),
            0,
            tok::SURFACE,
        );
    }
}

/// A CSS `box-shadow` (`offset`, `blur`, black at `alpha`) of `rect` as a mesh: the true gaussian of
/// a rectangle (sigma = blur / 2), which reaches much farther than egui's `Shadow` feather — above
/// a box whose shadow is offset downwards the two differ by ten levels. Corner radius is ignored
/// (a few pixels of a faint edge). Only worth its vertices for one panel that shows a shadow on
/// every side; it is painted clipped to whatever the caller leaves outside the box.
pub fn gaussian_shadow(rect: egui::Rect, offset: Vec2, blur: f32, alpha: u8) -> egui::Shape {
    fn erf(x: f32) -> f32 {
        let t = 1.0 / (1.0 + 0.3275911 * x.abs());
        let y = 1.0 - (((((1.061_405_4 * t - 1.453_152) * t) + 1.421_413_8) * t - 0.284_496_72) * t + 0.254_829_6) * t * (-x * x).exp();
        y.copysign(x)
    }
    let sigma = blur / 2.0;
    let cdf = |x: f32| 0.5 * (1.0 + erf(x / (sigma * std::f32::consts::SQRT_2)));
    let sh = rect.translate(offset);
    let reach = 3.0 * sigma;
    let axis = |lo: f32, hi: f32| -> Vec<f32> {
        let (a, b) = (lo - reach, hi + reach);
        let n = ((b - a) / 3.0).ceil() as usize;
        (0..=n).map(|i| a + (b - a) * i as f32 / n as f32).collect()
    };
    let xs = axis(sh.left(), sh.right());
    let ys = axis(sh.top(), sh.bottom());
    let gx: Vec<f32> = xs.iter().map(|&x| cdf(x - sh.left()) - cdf(x - sh.right())).collect();
    let gy: Vec<f32> = ys.iter().map(|&y| cdf(y - sh.top()) - cdf(y - sh.bottom())).collect();
    let mut mesh = egui::Mesh::default();
    for (j, &y) in ys.iter().enumerate() {
        for (i, &x) in xs.iter().enumerate() {
            let a = (alpha as f32 * gx[i] * gy[j]).round().clamp(0.0, 255.0) as u8;
            mesh.colored_vertex(egui::pos2(x, y), Color32::from_black_alpha(a));
        }
    }
    let w = xs.len() as u32;
    for j in 0..ys.len() as u32 - 1 {
        for i in 0..w - 1 {
            let k = j * w + i;
            mesh.add_triangle(k, k + 1, k + w);
            mesh.add_triangle(k + 1, k + w + 1, k + w);
        }
    }
    egui::Shape::mesh(mesh)
}

/// The width of the original's scrollbar: `.pa-ui ::-webkit-scrollbar` is 0.6 rem in a 16 px
/// root (measured: ten pixels, `#141312`, the whole panel high).
pub const SCROLLBAR_W: f32 = 10.0;
/// Chromium's stepper buttons, which the original's scrollbar keeps (12 px each).
const SCROLL_BUTTON: f32 = 12.0;

/// The kit's one scroll area: the original's classic Chromium scrollbar, painted in the tokens.
/// A `#141312` track [`SCROLLBAR_W`] wide with a 12 px arrow button at each end and a 6 px thumb
/// (`#37342f`, rounded, `#4a4744` hovered) in the 2 px of track left on either side. The bar is
/// laid out beside the content (the content loses ten pixels when it overflows, like the browser's
/// non-overlay bar) and costs nothing when there is nothing to scroll.
///
/// `head_above` is how far the track runs ABOVE the viewport: a popover's head is inside the
/// scrolling panel in the original, so its bar starts at the panel's top edge and the thumb's
/// length is a share of head plus body. `reset` sends the viewport back to the top (a popover
/// that was just opened).
pub fn pa_scroll<R>(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    max_height: f32,
    auto_shrink: [bool; 2],
    head_above: f32,
    reset: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    pa_scroll_bar(ui, salt, max_height, auto_shrink, head_above, reset, add).0
}

/// [`pa_scroll`] that also says where the bar was drawn (`None` while nothing overflows), for a
/// frame that paints its own bevel over the children and must leave the track clear of it.
pub fn pa_scroll_bar<R>(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    max_height: f32,
    auto_shrink: [bool; 2],
    head_above: f32,
    reset: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> (egui::scroll_area::ScrollAreaOutput<R>, Option<egui::Rect>) {
    pa_scroll_k(ui, salt, max_height, auto_shrink, head_above, reset, 1.0, add)
}

/// [`pa_scroll_bar`] at `k` times the bar's size. The helmet well's bar is 1.5 times the panel's
/// (15 px, 9 px thumb, 18 px buttons, a five-row arrow), measured on the original.
#[allow(clippy::too_many_arguments)]
pub fn pa_scroll_k<R>(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    max_height: f32,
    auto_shrink: [bool; 2],
    head_above: f32,
    reset: bool,
    k: f32,
    add: impl FnOnce(&mut Ui) -> R,
) -> (egui::scroll_area::ScrollAreaOutput<R>, Option<egui::Rect>) {
    pa_scroll_k_with(ui, salt, max_height, auto_shrink, head_above, reset, k, |a| a, add)
}

/// [`pa_scroll_k`] with a last word on the scroll area (a view that sticks to its bottom, or opens
/// at a given offset, says so in `tweak`).
#[allow(clippy::too_many_arguments)]
pub fn pa_scroll_k_with<R>(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    max_height: f32,
    auto_shrink: [bool; 2],
    head_above: f32,
    reset: bool,
    k: f32,
    tweak: impl FnOnce(egui::ScrollArea) -> egui::ScrollArea,
    add: impl FnOnce(&mut Ui) -> R,
) -> (egui::scroll_area::ScrollAreaOutput<R>, Option<egui::Rect>) {
    let pal = ui.data(|d| d.get_temp::<ScrollPalette>(palette_id())).unwrap_or(ScrollPalette::PANEL);
    let bar_w = SCROLLBAR_W * k;
    let button = SCROLL_BUTTON * k;
    let inset = 2.0 * k;
    let salt = egui::Id::new(salt);
    let key = ui.id().with(("pa-scroll-over", salt));
    let over = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    let w = ui.available_width();
    let inner_w = if over { w - bar_w } else { w };
    let origin = ui.available_rect_before_wrap().min;
    let child_rect = egui::Rect::from_min_size(origin, Vec2::new(inner_w, ui.available_height()));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(child_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let mut area = egui::ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink(auto_shrink)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .max_height(max_height);
    // The browser's furthest scroll is a whole number of pixels, rounded DOWN (a 1190.69 px
    // overflow scrolls 1190), where egui's is the exact fraction. At the end the content therefore
    // sits up to a pixel lower in the browser, which flips the rounding of every line of text.
    let prev_key = key.with("prev-end");
    if reset {
        area = area.vertical_scroll_offset(0.0);
    } else if let Some((aid, max_prev)) = ui.data(|d| d.get_temp::<(egui::Id, f32)>(prev_key))
        && let Some(st) = egui::scroll_area::State::load(ui.ctx(), aid)
        && st.offset.y >= max_prev - 0.01
        && max_prev.fract() > 0.01
    {
        area = area.vertical_scroll_offset(max_prev.floor());
    }
    let mut out = tweak(area).show(&mut child, add);
    // `inner_rect` is the room offered; an area that shrinks to its content is only that tall.
    let mut vp = out.inner_rect;
    if auto_shrink[1] {
        vp.set_height(vp.height().min(out.content_size.y));
    }
    let content = out.content_size.y;
    ui.data_mut(|d| d.insert_temp(prev_key, (out.id, content - vp.height())));
    let overflow = content > vp.height() + 0.5;
    if overflow != over {
        ui.data_mut(|d| d.insert_temp(key, overflow));
        ui.ctx().request_repaint();
    }
    ui.allocate_rect(egui::Rect::from_min_max(origin, egui::pos2(origin.x + w, vp.bottom())), Sense::hover());
    if !overflow {
        return (out, None);
    }
    let bar = egui::Rect::from_min_max(
        egui::pos2((origin.x + w - bar_w).round(), (vp.top() - head_above).round()),
        egui::pos2((origin.x + w).round(), vp.bottom().round()),
    );
    let view = bar.height();
    let total = content + head_above;
    let max_off = (total - view).max(1.0);
    let track = (view - 2.0 * button).max(1.0);
    let thumb_len = (track * view / total).clamp(20.0_f32.min(track), track);
    let room = (track - thumb_len).max(1.0);
    let mut off = out.state.offset.y;
    let thumb_at = |off: f32| bar.top() + button + (off / max_off).clamp(0.0, 1.0) * room;
    let thumb_rect = |off: f32| {
        let y = thumb_at(off);
        egui::Rect::from_min_size(egui::pos2(bar.left() + inset, y), Vec2::new(bar_w - 2.0 * inset, thumb_len))
    };
    let id = key;
    let up = egui::Rect::from_min_size(bar.min, Vec2::new(bar_w, button));
    let down = egui::Rect::from_min_max(egui::pos2(bar.left(), bar.bottom() - button), bar.max);
    let tr = thumb_rect(off);
    let r_thumb = ui.interact(tr, id.with("thumb"), Sense::drag());
    let r_up = ui.interact(up, id.with("up"), Sense::click());
    let r_down = ui.interact(down, id.with("down"), Sense::click());
    let above = egui::Rect::from_min_max(egui::pos2(bar.left(), up.bottom()), egui::pos2(bar.right(), tr.top()));
    let below = egui::Rect::from_min_max(egui::pos2(bar.left(), tr.bottom()), egui::pos2(bar.right(), down.top()));
    let r_above = ui.interact(above, id.with("above"), Sense::click());
    let r_below = ui.interact(below, id.with("below"), Sense::click());
    // A browser's scrollbar keeps the arrow.
    no_hand(&r_above);
    no_hand(&r_below);
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    let before = off;
    if r_thumb.drag_started() {
        ui.data_mut(|d| d.insert_temp(id.with("grab"), off));
    }
    if r_thumb.dragged() {
        let start = ui.data(|d| d.get_temp::<f32>(id.with("grab"))).unwrap_or(off);
        if let Some(delta) = r_thumb.total_drag_delta() {
            off = start + delta.y / room * max_off;
        }
    }
    if r_up.is_pointer_button_down_on() {
        off -= 480.0 * dt;
        ui.ctx().request_repaint();
    }
    if r_down.is_pointer_button_down_on() {
        off += 480.0 * dt;
        ui.ctx().request_repaint();
    }
    // The wheel over the bar scrolls too, as it does over the browser's own.
    if ui.rect_contains_pointer(bar) {
        off -= ui.input(|i| i.smooth_scroll_delta.y);
    }
    if r_above.clicked() {
        off -= 0.875 * vp.height();
    }
    if r_below.clicked() {
        off += 0.875 * vp.height();
    }
    off = off.clamp(0.0, max_off);
    if (off - before).abs() > 0.01 {
        out.state.offset.y = off;
        out.state.store(ui.ctx(), out.id);
        ui.ctx().request_repaint();
    }
    let painter = ui.painter();
    painter.rect_filled(bar, 0, pal.track);
    let thumb = thumb_rect(off);
    let thumb_col = if r_thumb.hovered() || r_thumb.dragged() { pal.thumb_hover } else { pal.thumb };
    painter.rect_filled(thumb, CornerRadius::same((3.0 * k).round() as u8), thumb_col);
    // The arrow caps: a 6-4-2 pixel triangle, three rows high.
    let cx = bar.left() + bar_w / 2.0;
    let row = |y: f32, half: f32| {
        pixel_rect(
            painter,
            egui::Rect::from_min_max(egui::pos2((cx - half).round(), y), egui::pos2((cx + half).round().max((cx - half).round() + 1.0), y + 1.0)),
            pal.arrow,
        );
    };
    // The caps: 6-4-2 pixels over three rows (panel), 9-7-5-3-1 over five (well).
    let halves: &[f32] = if k > 1.2 { &[0.5, 1.5, 2.5, 3.5, 4.5] } else { &[1.0, 2.0, 3.0] };
    let (up_off, down_off) = if k > 1.2 { (6.0, 6.0) } else { (4.0, 5.0) };
    for (i, h) in halves.iter().enumerate() {
        row(up.top() + up_off + i as f32, *h);
        row(down.top() + down_off + (halves.len() - 1 - i) as f32, *h);
    }
    (out, Some(bar))
}

/// A pixel-aligned filled rectangle without egui's edge feathering. `rect_filled` fades the rim of a
/// shape by a pixel, which leaves a rectangle one pixel wide or high (a hand-drawn arrow tip, a glyph
/// painted pixel by pixel) invisible; a bare mesh quad is exactly what it says.
pub fn pixel_rect(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let mut mesh = egui::epaint::Mesh::default();
    mesh.add_colored_rect(rect, color);
    painter.add(egui::Shape::mesh(mesh));
}

/// Colours of [`pa_scroll_k_with`]'s bar. The panels use the dark tokens; the admin page is the
/// browser's own classic bar on a white page (set with [`set_scroll_palette`] around the area).
#[derive(Clone, Copy)]
pub struct ScrollPalette {
    pub track: Color32,
    pub thumb: Color32,
    pub thumb_hover: Color32,
    pub arrow: Color32,
}

impl ScrollPalette {
    /// The panels' bar: `#141312` track, `#37342f` thumb.
    pub const PANEL: Self = Self {
        track: tok::DEEP_INSET,
        thumb: tok::SEGMENT_ON,
        thumb_hover: BEVEL_TOP_HOVER,
        arrow: tok::SEGMENT_ON,
    };
    /// Chromium's default bar as the admin page shows it (measured: track 252, thumb and arrows 139).
    pub const CLASSIC: Self = Self {
        track: Color32::from_rgb(0xfc, 0xfc, 0xfc),
        thumb: Color32::from_rgb(0x8b, 0x8b, 0x8b),
        thumb_hover: Color32::from_rgb(0x70, 0x70, 0x70),
        arrow: Color32::from_rgb(0x8b, 0x8b, 0x8b),
    };
}

fn palette_id() -> egui::Id {
    egui::Id::new("pa-scroll-palette")
}

/// The palette the scroll areas below this `ui` paint with (until it is set again).
pub fn set_scroll_palette(ui: &Ui, pal: ScrollPalette) {
    ui.data_mut(|d| d.insert_temp(palette_id(), pal));
}

const BEVEL_TOP_HOVER: Color32 = Color32::from_rgb(0x4a, 0x47, 0x44);

/// Line height of a row of `.pa-menurow` text. The browser takes the line box from whichever font
/// supplied a glyph, and for a few symbols that is a taller one (measured in the original's boxes:
/// a shield makes the row 65 px instead of 54, a `▤` 58).
fn glyph_line_h(text: &str) -> f32 {
    let mut h: f32 = 24.0;
    for c in text.chars() {
        match c {
            '\u{1F6E1}' => h = h.max(35.0),
            '\u{25A4}' => h = h.max(28.0),
            _ => {}
        }
    }
    h
}

/// Where the browser puts the baseline of a row whose line box was stretched by a fallback glyph:
/// measured against the original, a shield row's text sits 2 px above the middle and a `▤` row's
/// 2 px below it.
fn glyph_dy(text: &str) -> f32 {
    if text.contains('\u{1F6E1}') {
        -2.0
    } else if text.contains('\u{25A4}') {
        1.5
    } else {
        0.0
    }
}

/// `.pa-menurow`: icon + label at 1.05 rem, an optional right-hand `.sub` at 0.8 rem, 0.65 / 0.75 rem
/// padding, a 2 px border and bevel, and 0.5 rem below it. `here` is yellow, `danger` the dark red.
pub fn pa_menurow(ui: &mut Ui, label: &str, sub: Option<&str>, here: bool, danger: bool) -> Response {
    let font = FontId::proportional(1.05 * tok::REM);
    let sub_font = FontId::proportional(0.8 * tok::REM);
    let pad_x = 0.75 * tok::REM;
    let pad_y = 0.65 * tok::REM;
    let mut line = glyph_line_h(label);
    if let Some(sb) = sub {
        line = line.max(glyph_line_h(sb));
    }
    let h = line + 2.0 * pad_y + 2.0 * tok::BORDER_W;
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    ui.add_space(0.5 * tok::REM);
    let (fill, top, bottom, color) = if danger {
        (tok::DANGER, tok::DANGER_TOP, tok::DANGER_BOTTOM, Color32::from_rgb(0xf1, 0xd0, 0xd6))
    } else {
        (tok::RAISED, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, if here { tok::HIGHLIGHT } else { tok::TEXT })
    };
    let radius = (0.45 * tok::REM) as u8;
    ui.painter().rect(
        rect,
        CornerRadius::same(radius),
        fill_for(&resp, fill),
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Inside,
    );
    paint_bevel(ui, rect, top, bottom, radius);
    let cy = rect.center().y + glyph_dy(label);
    crate::emoji::paint_text(
        ui.painter(),
        rect.left() + tok::BORDER_W + pad_x,
        cy,
        label,
        &font,
        color,
    );
    if let Some(sb) = sub {
        let sw = crate::emoji::text_width(ui.painter(), sb, &sub_font, tok::DIM);
        crate::emoji::paint_text(
            ui.painter(),
            rect.right() - tok::BORDER_W - pad_x - sw,
            // A line stretched by the ☰ fallback glyph sits a pixel higher (measured in `menu`).
            cy - if sb.contains('\u{2630}') { 1.0 } else { 0.0 },
            sb,
            &sub_font,
            tok::DIM,
        );
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    resp
}

/// `.pa-whoami .admin` / `#pa-userinfo .admin`: the red `★ Admin` chip. `size` is its type size
/// (15.6 px beside the name, 17 px in Settings); padding .05 / .4 rem, 2 px border, .3 rem radius.
pub fn admin_chip(ui: &mut Ui, size: f32) -> Response {
    let font = FontId::proportional(size);
    let text = "\u{2605} Admin";
    let tw = crate::emoji::text_width(ui.painter(), text, &font, Color32::WHITE);
    let line = (size * 1.15).round();
    let w = tw + 2.0 * (0.4 * tok::REM) + 2.0 * tok::BORDER_W;
    let h = line + 2.0 * (0.05 * tok::REM) + 2.0 * tok::BORDER_W;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let radius = (0.3 * tok::REM) as u8;
    ui.painter().rect(
        rect,
        CornerRadius::same(radius),
        tok::PRIMARY,
        Stroke::new(tok::BORDER_W, tok::BORDER),
        egui::StrokeKind::Inside,
    );
    paint_bevel(ui, rect, tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM, radius);
    crate::emoji::paint_text(
        ui.painter(),
        rect.left() + tok::BORDER_W + 0.4 * tok::REM,
        rect.center().y + 1.0,
        text,
        &font,
        Color32::WHITE,
    );
    resp
}

/// The size of `#pa-zones button` and its kin: 0.85 rem type, padding .32 / .6 rem, a 2 px border.
/// A label of plain text has a 17 px line; one with an icon in it takes the taller line of the
/// fallback font (measured: 33.8 and 36.8 px high).
pub fn small_button_size(painter: &egui::Painter, label: &str) -> Vec2 {
    let font = FontId::proportional(0.85 * tok::REM);
    let tw = crate::emoji::text_width(painter, label, &font, tok::TEXT);
    let line = if label.is_ascii() { 17.0 } else { 20.0 };
    Vec2::new(tw + 2.0 * (0.6 * tok::REM) + 2.0 * tok::BORDER_W, line + 2.0 * (0.32 * tok::REM) + 2.0 * tok::BORDER_W)
}

/// How a rect-placed button looks.
#[derive(Clone, Copy)]
pub struct Look {
    pub fill: Color32,
    pub top: Color32,
    pub bottom: Color32,
    pub text: Color32,
    pub size: f32,
    pub radius: u8,
}

impl Look {
    /// `#pa-zones button`: 0.85 rem on the inset surface, .3 rem corners.
    pub const SMALL: Look = Look {
        fill: tok::INSET,
        top: tok::BEVEL_TOP,
        bottom: tok::BEVEL_BOTTOM,
        text: tok::TEXT,
        size: 0.85 * tok::REM,
        radius: 6,
    };
    /// `.pa-b` (Settings' full-width buttons): 18 px, .35 rem corners.
    pub const PA_B: Look = Look { size: 18.0, radius: 7, ..Look::SMALL };
    /// `.pa-b` at its stylesheet size (0.85 rem), as the list rows of Assets use it.
    pub const PA_B_17: Look = Look { radius: 7, ..Look::SMALL };
    /// `.pa-b.wide` at the foot of Settings: 19 px on `#292725`, text `#ece9e4`.
    pub const WIDE: Look = Look {
        fill: Color32::from_rgb(0x29, 0x27, 0x25),
        text: Color32::from_rgb(0xec, 0xe9, 0xe4),
        size: 19.0,
        radius: 7,
        ..Look::SMALL
    };
}

/// Paints and senses a button in `rect` with `look`, text centred.
pub fn button_at_look(ui: &mut Ui, rect: egui::Rect, label: &str, look: Look, tone: Tone) -> Response {
    button_at_look_dy(ui, rect, label, look, tone, 0.0)
}

/// [`button_at_look`] with the label `dy` px lower: Chromium rounds a line box that does not fit
/// the button evenly (a 40 px `button.act` has its label a pixel under the centre egui finds).
pub fn button_at_look_dy(ui: &mut Ui, rect: egui::Rect, label: &str, look: Look, tone: Tone, dy: f32) -> Response {
    let enabled = ui.is_enabled();
    let resp = ui.interact(
        rect,
        ui.id().with(("rect-button", label, rect.min.x as i32, rect.min.y as i32)),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let (fill, top, bottom, text) = match tone {
        Tone::Plain => (look.fill, look.top, look.bottom, look.text),
        Tone::Primary => (tok::PRIMARY, tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM, Color32::WHITE),
        Tone::Danger => (tok::DANGER, tok::DANGER_TOP, tok::DANGER_BOTTOM, Color32::from_rgb(0xf1, 0xd0, 0xd6)),
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    // A disabled button is dimmed as ONE picture: `add_enabled_ui` multiplies the opacity of the
    // painter (`Visuals::disabled_alpha`, .5 like `#pa-avatar button:disabled`), so fill, border,
    // bevel and text all fade together. The text used to be faded once more by hand, which left
    // the label at a quarter of its colour on a half-faded button.
    ui.painter().rect(rect, CornerRadius::same(look.radius), fill_for(&resp, fill), Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
    paint_bevel(ui, rect, top, bottom, look.radius);
    let font = FontId::proportional(look.size);
    let tw = crate::emoji::text_width(ui.painter(), label, &font, text);
    crate::emoji::paint_text(ui.painter(), rect.center().x - tw / 2.0, rect.center().y + dy, label, &font, text);
    resp
}

/// `.pa-chip` (the tabs of Assets): 0.85 rem type, padding .35 / .75 rem, a 2 px border, .4 rem
/// corners and a bevel; the one that is `on` is primary.
pub fn pa_chip(ui: &mut Ui, label: &str, on: bool) -> Response {
    let font = FontId::proportional(0.85 * tok::REM);
    let tw = crate::emoji::text_width(ui.painter(), label, &font, tok::MUTED);
    let size = Vec2::new(tw + 2.0 * (0.75 * tok::REM + tok::BORDER_W), 17.0 + 2.0 * (0.35 * tok::REM) + 2.0 * tok::BORDER_W);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let (fill, top, bottom, text) = if on {
        (tok::PRIMARY, tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM, Color32::WHITE)
    } else {
        (tok::INSET, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, tok::MUTED)
    };
    let radius = (0.4 * tok::REM) as u8;
    ui.painter().rect(rect, CornerRadius::same(radius), fill_for(&resp, fill), Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
    paint_bevel(ui, rect, top, bottom, radius);
    crate::emoji::paint_text(ui.painter(), rect.left() + tok::BORDER_W + 0.75 * tok::REM, rect.center().y, label, &font, text);
    resp
}

/// The size of a `.pa-b` button at 0.85 rem: padding .4 / .7 rem, a 2 px border.
pub fn pa_b_size(painter: &egui::Painter, label: &str) -> Vec2 {
    let font = FontId::proportional(0.85 * tok::REM);
    let tw = crate::emoji::text_width(painter, label, &font, tok::TEXT);
    Vec2::new(tw + 2.0 * (0.7 * tok::REM + tok::BORDER_W), 17.0 + 2.0 * (0.4 * tok::REM) + 2.0 * tok::BORDER_W)
}

/// Paints and senses a small button in `rect` (see [`small_button_size`]), text centred.
pub fn small_button_at(ui: &mut Ui, rect: egui::Rect, label: &str, tone: Tone) -> Response {
    button_at_look(ui, rect, label, Look::SMALL, tone)
}

/// `.pa-input`: the field of Settings and the dialogs — inset surface, 2 px border, bevel, 0.95 rem
/// type, padding .4 / .55 rem. Placed in `rect`; returns the text edit's response.
pub fn pa_input(ui: &mut Ui, rect: egui::Rect, text: &mut String, hint: &str, password: bool, editable: bool) -> Response {
    pa_input_id(ui, rect, None, text, hint, password, editable, usize::MAX)
}

/// [`pa_input`] with an explicit widget id (several fields in one dialog) and a character limit.
#[allow(clippy::too_many_arguments)]
pub fn pa_input_id(
    ui: &mut Ui,
    rect: egui::Rect,
    id: Option<egui::Id>,
    text: &mut String,
    hint: &str,
    password: bool,
    editable: bool,
    char_limit: usize,
) -> Response {
    pa_input_inset(ui, rect, id, text, hint, password, editable, char_limit, 0.0)
}

/// [`pa_input_id`] with the text's side inset reduced by `trim` px on both sides (the Settings
/// panel's fields start their text 11 px from the box edge, the others 13).
#[allow(clippy::too_many_arguments)]
pub fn pa_input_inset(
    ui: &mut Ui,
    rect: egui::Rect,
    id: Option<egui::Id>,
    text: &mut String,
    hint: &str,
    password: bool,
    editable: bool,
    char_limit: usize,
    trim: f32,
) -> Response {
    pa_input_sized(ui, rect, id, text, hint, password, editable, char_limit, trim, 0.95 * tok::REM, tok::REM)
}

/// [`pa_input_inset`] at another type size (`.mx-emoji-q` is .85 rem): the same box and padding,
/// `size` for the typed text and `hint_size` for the placeholder (measured per field on the
/// original: 20 px over the stock 19 px field, 17 px over the 17 px one).
#[allow(clippy::too_many_arguments)]
pub fn pa_input_sized(
    ui: &mut Ui,
    rect: egui::Rect,
    id: Option<egui::Id>,
    text: &mut String,
    hint: &str,
    password: bool,
    editable: bool,
    char_limit: usize,
    trim: f32,
    size: f32,
    hint_size: f32,
) -> Response {
    ui.painter().rect(rect, CornerRadius::same(7), tok::INSET, Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
    paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 7);
    let inner = egui::Rect::from_min_max(
        rect.min + Vec2::new(tok::BORDER_W + 0.55 * tok::REM - trim, tok::BORDER_W + 0.4 * tok::REM - 2.0),
        rect.max - Vec2::new(tok::BORDER_W + 0.55 * tok::REM - trim, tok::BORDER_W + 0.4 * tok::REM),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.visuals_mut().override_text_color = Some(tok::TEXT);
    let mut edit = egui::TextEdit::singleline(text)
        .font(FontId::proportional(size))
        .frame(Frame::NONE)
        .margin(Margin::ZERO)
        .password(password)
        .interactive(editable)
        .char_limit(char_limit)
        .desired_width(inner.width());
    if let Some(id) = id {
        edit = edit.id(id);
    }
    let r = child.add(edit);
    if text.is_empty() {
        // The browser's own placeholder grey (`::placeholder` is darkgray at .54 = #757575), a pixel
        // above where the typed text would sit.
        crate::emoji::paint_text(ui.painter(), inner.left(), inner.center().y, hint, &FontId::proportional(hint_size), Color32::from_rgb(0x75, 0x75, 0x75));
    }
    r
}

/// The admin page's `input`: inset surface, 2 px border, bevel, 7 px corners, 18 px type, padding
/// 13 / 10, placeholder #757575 at the typed size. Placed in `rect`; returns the edit's response.
#[allow(clippy::too_many_arguments)]
pub fn adm_field(
    ui: &mut Ui,
    rect: egui::Rect,
    id: egui::Id,
    text: &mut String,
    hint: &str,
    password: bool,
    char_limit: usize,
) -> Response {
    ui.painter().rect(rect, CornerRadius::same(7), tok::INSET, Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
    paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 7);
    let inner = rect.shrink2(Vec2::new(13.0, 10.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.visuals_mut().override_text_color = Some(tok::TEXT);
    let r = child.add(
        egui::TextEdit::singleline(text)
            .id(id)
            .font(FontId::proportional(18.0))
            .frame(Frame::NONE)
            .margin(Margin::ZERO)
            .password(password)
            .char_limit(char_limit)
            .desired_width(inner.width()),
    );
    if r.has_focus() {
        // `:focus`: the accent border over the bevel.
        ui.painter().rect_stroke(rect, CornerRadius::same(7), Stroke::new(tok::BORDER_W, tok::PRIMARY), egui::StrokeKind::Inside);
    }
    if text.is_empty() {
        ui.painter().text(
            egui::pos2(inner.left(), inner.center().y),
            egui::Align2::LEFT_CENTER,
            hint,
            FontId::proportional(18.0),
            Color32::from_rgb(0x75, 0x75, 0x75),
        );
    }
    r
}

/// Text with a letter spacing, upper-cased, painted per character (`.fld label`, `.grouplbl`).
/// Returns the width.
pub fn paint_spaced(painter: &egui::Painter, x: f32, cy: f32, text: &str, font: &FontId, color: Color32, spacing: f32) -> f32 {
    let mut cx = x;
    crate::emoji::record_text(painter, x, cy, &text.to_uppercase(), font);
    for ch in text.to_uppercase().chars() {
        cx += crate::emoji::paint_text(painter, cx, cy, &ch.to_string(), font, color) + spacing;
    }
    cx - x
}

/// `.fld label`: 0.78 rem, upper case, 0.5 px letter spacing, dim, 16 px high and 6 px above what it
/// labels.
pub fn field_label(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
    paint_spaced(ui.painter(), rect.left(), rect.top() + 8.0, text, &FontId::proportional(0.78 * tok::REM), tok::DIM, 0.5);
}

/// The size of a `.pa-b` in a dialog: 0.85 rem type on a 17 px line (20 when it carries an emoji),
/// padding .4 / .7 rem, a 2 px border.
pub fn dialog_b_size(painter: &egui::Painter, label: &str) -> Vec2 {
    let font = FontId::proportional(0.85 * tok::REM);
    let tw = crate::emoji::text_width(painter, label, &font, tok::TEXT);
    let line = if label.is_ascii() { 17.0 } else { 20.0 };
    Vec2::new((tw + 2.0 * (0.7 * tok::REM + tok::BORDER_W)).round(), line + 2.0 * (0.4 * tok::REM) + 2.0 * tok::BORDER_W)
}

/// A `.pa-b` of [`dialog_b_size`] allocated in the current row; returns its response.
pub fn dialog_button(ui: &mut Ui, label: &str, tone: Tone) -> Response {
    let size = dialog_b_size(ui.painter(), label);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    button_at_look(ui, rect, label, Look::PA_B_17, tone)
}

/// Chromium's own checkbox (`appearance: auto`): 13 px, white with a grey edge, `#0075ff` and a white
/// tick when checked. `rect` is the box.
pub fn chrome_checkbox(ui: &mut Ui, rect: egui::Rect, on: &mut bool) -> Response {
    let resp = ui.interact(rect.expand(3.0), ui.id().with(("chk", rect.min.x as i32, rect.min.y as i32)), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let p = ui.painter();
    if *on {
        p.rect_filled(rect, CornerRadius::same(2), Color32::from_rgb(0x00, 0x75, 0xff));
        let c = rect.center();
        let pts = vec![c + Vec2::new(-3.6, 0.2), c + Vec2::new(-1.2, 2.8), c + Vec2::new(3.8, -2.8)];
        p.add(egui::Shape::line(pts, Stroke::new(1.8, Color32::WHITE)));
    } else {
        p.rect(rect, CornerRadius::same(2), Color32::WHITE, Stroke::new(1.0, Color32::from_rgb(0x76, 0x76, 0x76)), egui::StrokeKind::Inside);
    }
    resp
}

/// An `<input type=checkbox>` with `accent-color` (`#c51a1b`): the same 19 px box as the Mumble
/// window's (`pa-ui-comms/src/look.rs`), white with a grey edge, the accent and a white tick when on.
pub fn accent_checkbox(ui: &mut Ui, rect: egui::Rect, on: &mut bool) -> Response {
    let resp = ui.interact(rect.expand(3.0), ui.id().with(("achk", rect.min.x as i32, rect.min.y as i32)), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let p = ui.painter();
    if *on {
        p.rect_filled(rect, CornerRadius::same(3), tok::PRIMARY);
        let c = rect.center();
        let k = rect.width() / 13.0;
        let pts = vec![c + Vec2::new(-3.6, 0.2) * k, c + Vec2::new(-1.2, 2.8) * k, c + Vec2::new(3.8, -2.8) * k];
        p.add(egui::Shape::line(pts, Stroke::new(1.8 * k, Color32::WHITE)));
    } else {
        p.rect(rect, CornerRadius::same(3), Color32::WHITE, Stroke::new(1.0, Color32::from_rgb(0x76, 0x76, 0x76)), egui::StrokeKind::Inside);
    }
    resp
}

/// Chromium's own range input: a 4 px track in `#0075ff` up to the thumb and `#c4c4c4`-ish after
/// it, a 16 px round thumb. `rect` is the control's 16 px high box; `value` runs 0..1.
pub fn chrome_range(ui: &mut Ui, rect: egui::Rect, value: &mut f32) -> Response {
    let mut resp = ui.interact(rect, ui.id().with(("range", rect.min.x as i32, rect.min.y as i32)), Sense::click_and_drag());
    hand(&resp);
    let travel = rect.width() - 16.0;
    if let Some(pos) = resp.interact_pointer_pos()
        && (resp.dragged() || resp.clicked())
    {
        *value = ((pos.x - rect.left() - 8.0) / travel).clamp(0.0, 1.0);
        resp.mark_changed();
    }
    let blue = Color32::from_rgb(0x00, 0x75, 0xff);
    let cx = rect.left() + 8.0 + travel * *value;
    let y = rect.center().y;
    let track = |x0: f32, x1: f32, c: Color32| {
        ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(x0, y - 3.0), egui::pos2(x1, y + 3.0)), CornerRadius::same(3), c);
    };
    track(rect.left(), cx, blue);
    track(cx, rect.right(), Color32::from_rgb(0xef, 0xef, 0xef));
    ui.painter().circle_filled(egui::pos2(cx, y), 8.0, blue);
    resp
}

/// `.pa-seg`: the segmented control placed in a 434-wide row. Returns the index clicked.
pub fn seg_at(ui: &mut Ui, rect: egui::Rect, labels: &[&str], on: usize) -> Option<usize> {
    ui.painter().rect(rect, CornerRadius::same(10), tok::DEEP_INSET, Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
    let inner = rect.shrink(tok::BORDER_W + 0.25 * tok::REM);
    let gap = 0.35 * tok::REM;
    let font = FontId::proportional(0.95 * tok::REM);
    let n = labels.len() as f32;
    let mins: Vec<f32> = labels
        .iter()
        .map(|l| crate::emoji::text_width(ui.painter(), l, &font, tok::MUTED) + 2.0 * 0.3 * tok::REM)
        .collect();
    // flex: 1 with a content minimum — a button wider than its share keeps its width and the rest
    // split what is left.
    let mut widths = vec![0.0f32; labels.len()];
    let mut free = inner.width() - gap * (n - 1.0);
    let mut fixed = vec![false; labels.len()];
    loop {
        let open = fixed.iter().filter(|f| !**f).count() as f32;
        if open == 0.0 {
            break;
        }
        let share = free / open;
        let mut changed = false;
        for i in 0..labels.len() {
            if !fixed[i] && mins[i] > share {
                widths[i] = mins[i];
                fixed[i] = true;
                free -= mins[i];
                changed = true;
            }
        }
        if !changed {
            for i in 0..labels.len() {
                if !fixed[i] {
                    widths[i] = share;
                }
            }
            break;
        }
    }
    let mut x = inner.left();
    let mut clicked = None;
    for (i, l) in labels.iter().enumerate() {
        let r = egui::Rect::from_min_size(egui::pos2(x, inner.top()), Vec2::new(widths[i], inner.height()));
        let resp = ui.interact(r, ui.id().with(("seg", l, i)), Sense::click());
        if i == on {
            ui.painter().rect_filled(r, CornerRadius::same(7), tok::SEGMENT_ON);
            // inset 0 2px 0 rgba(255,255,255,.14), inset 0 -2px 0 rgba(0,0,0,.35)
            ui.painter().rect_filled(egui::Rect::from_min_size(r.min + Vec2::new(3.0, 0.0), Vec2::new(r.width() - 6.0, 2.0)), 0, Color32::from_rgb(0x53, 0x50, 0x4c));
            ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(r.left() + 3.0, r.bottom() - 2.0), Vec2::new(r.width() - 6.0, 2.0)), 0, Color32::from_rgb(0x24, 0x22, 0x1f));
        } else if resp.hovered() {
            // A segment that can be chosen shows it under the pointer, as every other control does.
            ui.painter().rect_filled(r, CornerRadius::same(7), tok::HOVER);
        }
        let col = if i == on { Color32::WHITE } else { tok::MUTED };
        let tw = crate::emoji::text_width(ui.painter(), l, &font, col);
        crate::emoji::paint_text(ui.painter(), r.center().x - tw / 2.0, r.center().y, l, &font, col);
        if resp.clicked() {
            clicked = Some(i);
        }
        x += widths[i] + gap;
    }
    clicked
}

/// Greedy word wrap at `width`, the way the browser breaks a line at its spaces.
pub fn wrap_words(painter: &egui::Painter, text: &str, font: &FontId, width: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split(' ') {
        let cand = if cur.is_empty() { word.to_owned() } else { format!("{cur} {word}") };
        if cur.is_empty() || crate::emoji::text_width(painter, &cand, font, tok::TEXT) <= width {
            cur = cand;
        } else {
            lines.push(std::mem::replace(&mut cur, word.to_owned()));
        }
    }
    lines.push(cur);
    lines
}

/// `.hint`: wrapped 0.8 rem lines (16 px each) in the dim colour, painted rather than laid out so
/// the line pitch is the browser's.
pub fn hint_block(ui: &mut Ui, text: &str) {
    let font = FontId::proportional(0.8 * tok::REM);
    let lines = wrap_words(ui.painter(), text, &font, ui.available_width());
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0 * lines.len() as f32), Sense::hover());
    for (i, l) in lines.iter().enumerate() {
        crate::emoji::paint_text(ui.painter(), rect.left(), rect.top() + 16.0 * i as f32 + 8.0, l, &font, tok::DIM);
    }
}

/// `.hint`: a wrapped 0.8 rem line in the dim colour.
pub fn hint(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(0.8 * tok::REM).color(tok::DIM)).wrap());
}

/// A single-line text field in the house look. Returns the response (`lost_focus()` +
/// Enter is the usual "submit").
pub fn text_field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(RichText::new(hint).color(tok::DIM))
            .desired_width(width)
            .background_color(tok::DEEP_INSET)
            .margin(Margin::symmetric(8, 6)),
    )
}

/// A muted caption (`label` in a form).
pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(tok::MUTED).size(13.0));
}

/// A centred modal dialog over a dimmed backdrop (`paDialog`). Returns the index of the button
/// pressed this frame, if any. Escape counts as the LAST button (the cancel by convention).
pub fn dialog(ctx: &egui::Context, id: &str, title: &str, message: &str, buttons: &[(&str, Tone)]) -> Option<usize> {
    dialog_max(ctx, id, title, message, buttons, f32::MAX)
}

/// [`dialog`] in a page whose `*` is `border-box` (the admin overlay): `max-width: 24rem` then
/// bounds the whole box, so the content is 52 px narrower than the main page's 480.
pub fn dialog_border_box(ctx: &egui::Context, id: &str, title: &str, message: &str, buttons: &[(&str, Tone)]) -> Option<usize> {
    dialog_max(ctx, id, title, message, buttons, MODAL_MAX_W - 52.0)
}

fn dialog_max(ctx: &egui::Context, id: &str, title: &str, message: &str, buttons: &[(&str, Tone)], max_content: f32) -> Option<usize> {
    MODAL_MAX.with(|m| m.set(max_content.min(MODAL_MAX_CONTENT)));
    let r = dialog_inner(ctx, id, title, message, buttons, max_content);
    MODAL_MAX.with(|m| m.set(MODAL_MAX_CONTENT));
    r
}

fn dialog_inner(ctx: &egui::Context, id: &str, _title: &str, message: &str, buttons: &[(&str, Tone)], max_content: f32) -> Option<usize> {
    // `#pa-modal .box`, as `paDialog` builds it: the message, then the foot with the cancel (the
    // last button given) leftmost and the action beside it.
    let labels: Vec<&str> = buttons.iter().map(|(l, _)| *l).collect();
    let shown: Vec<(&str, Tone)> = buttons.iter().rev().copied().collect();
    let probe = egui::Painter::new(ctx.clone(), egui::LayerId::background(), egui::Rect::EVERYTHING);
    let content_w = modal_content_width(&probe, &[message], modal_foot_width(&probe, &labels)).min(max_content);
    let mut pressed = None;
    modal_window(ctx, egui::Id::new(id), content_w, |ui| {
        modal_msg(ui, message, tok::TEXT);
        if let Some(i) = modal_foot(ui, &shown) {
            pressed = Some(buttons.len() - 1 - i);
        }
    });
    if pressed.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !buttons.is_empty() {
        pressed = Some(buttons.len() - 1);
    }
    pressed
}

// ---- `ui/dialog.ts`: the `#pa-modal` box --------------------------------------------------------
//
// A native `<dialog>` with a `.box`: 2 px border and 0.6 rem corners, padding 1.1 / 1.2 rem, its
// width the widest of the message and the foot (shrink to fit, at most 24 rem), a 1.05 rem message
// on a 1.4 line with 1 rem under it, 44 px inputs and buttons (1 rem type, .5 / .9 rem padding)
// 0.6 rem apart, right-aligned, and a 55 % black backdrop.

/// The 55 % black backdrop of `<dialog>::backdrop`. It reads as the original's only because the client
/// blends on encoded values like a browser (`pa-client/src/gamma.rs`); in linear light the same alpha
/// left the 136-grey road at 94 instead of 61.
pub const BACKDROP: Color32 = Color32::from_black_alpha(140);
/// The intrinsic width of a dialog's text input (`size=20` at 1 rem, plus its padding and border).
pub const MODAL_INPUT_W: f32 = 254.0;
/// The widest line a dialog message may be (`max-width: 24rem`).
pub const MODAL_MAX_W: f32 = 24.0 * tok::REM;
/// The widest message line: `max-width: 24rem` limits the CONTENT (content-box), so the box is
/// 24 rem plus its 24 px side padding and 2 px border (532 px).
pub const MODAL_MAX_CONTENT: f32 = MODAL_MAX_W;
/// A dialog message line (1.05 rem on a 1.4 line height).
pub const MODAL_LINE: f32 = 29.4;
/// A dialog input and a dialog button.
pub const MODAL_CONTROL_H: f32 = 44.0;
/// The space under a message, an input and a field row (1 rem).
pub const MODAL_GAP: f32 = 20.0;

fn modal_font() -> FontId {
    FontId::proportional(1.05 * tok::REM)
}

/// The lines a message breaks into (newlines kept, words wrapped at [`MODAL_MAX_W`]).
pub fn modal_lines(painter: &egui::Painter, text: &str) -> Vec<String> {
    let max = modal_max_content();
    text.split('\n').flat_map(|p| wrap_words(painter, p, &modal_font(), max)).collect()
}

thread_local! {
    /// The widest content the dialog being laid out may have (see [`dialog_border_box`]).
    static MODAL_MAX: std::cell::Cell<f32> = const { std::cell::Cell::new(MODAL_MAX_CONTENT) };
}

fn modal_max_content() -> f32 {
    MODAL_MAX.with(|m| m.get())
}

/// The content width of a dialog: the widest message line, but no less than `min`.
pub fn modal_content_width(painter: &egui::Painter, texts: &[&str], min: f32) -> f32 {
    let font = modal_font();
    let mut w = min;
    for t in texts {
        let lines = modal_lines(painter, t);
        // A message that wrapped fills the box to its maximum, as a block does.
        if lines.len() > 1 {
            return modal_max_content();
        }
        for l in lines {
            w = w.max(crate::emoji::text_width(painter, &l, &font, tok::TEXT));
        }
    }
    w.min(modal_max_content()).max(min)
}

/// The width of a row of dialog buttons ([`modal_foot`]).
pub fn modal_foot_width(painter: &egui::Painter, labels: &[&str]) -> f32 {
    let font = FontId::proportional(tok::REM);
    let sum: f32 = labels.iter().map(|l| crate::emoji::text_width(painter, l, &font, tok::TEXT) + 2.0 * (0.9 * tok::REM + tok::BORDER_W)).sum();
    sum + 12.0 * labels.len().saturating_sub(1) as f32
}

/// A message paragraph, painted line by line, with its 1 rem below.
pub fn modal_msg(ui: &mut Ui, text: &str, color: Color32) {
    let font = modal_font();
    for l in modal_lines(ui.painter(), text) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), MODAL_LINE), Sense::hover());
        crate::emoji::paint_text(ui.painter(), rect.left(), rect.center().y, &l, &font, color);
    }
    ui.add_space(MODAL_GAP);
}

/// The backdrop and the box. `content_w` is the width inside the padding. Returns whether the
/// backdrop was clicked.
pub fn modal_window(ctx: &egui::Context, id: egui::Id, content_w: f32, body: impl FnOnce(&mut Ui)) -> bool {
    let screen = ctx.content_rect();
    let clicked = egui::Area::new(id.with("backdrop"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.painter().rect_filled(screen, CornerRadius::ZERO, BACKDROP);
            ui.allocate_rect(screen, Sense::click()).clicked()
        })
        .inner;
    // A browser lays the box out centred at fractions of a pixel (a 170.8 px box at y 364.6, its
    // children at fractions below that) and paints each edge on the nearest whole pixel. egui
    // snaps the whole window to a pixel instead, so every fraction below it started from the wrong
    // place and a row landed one pixel high. The window's layer is moved by what the snap took
    // away (a fractional transform; the tessellator then rounds edges like the browser does).
    let centre = screen.center();
    let out = egui::Window::new("pa-modal-box")
        .id(id)
        .order(egui::Order::Foreground)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(panel_frame())
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            Frame::new().inner_margin(Margin { left: 24, right: 24, top: 22, bottom: 22 }).show(ui, |ui| {
                ui.set_width(content_w);
                crate::emoji::set_screen_snap(true);
                body(ui);
                crate::emoji::set_screen_snap(false);
            });
            paint_bevel(ui, ui.min_rect().expand(tok::BORDER_W), tok::PANEL_BEVEL_TOP, tok::PANEL_BEVEL_BOTTOM, tok::PANEL_RADIUS);
        });
    if let Some(out) = out {
        let rect = out.response.rect;
        let ideal = egui::Rect::from_center_size(centre, rect.size());
        ctx.set_transform_layer(
            out.response.layer_id,
            egui::emath::TSTransform::from_translation(ideal.min - rect.min),
        );
    }
    clicked
}

/// `#pa-modal input`: 1 rem type on the inset surface, .5 / .6 rem padding, a 2 px border and the
/// bevel; focused it gets Chromium's ring (1 px white outside, a near-black border). Placed in
/// `rect`, 44 px high.
#[allow(clippy::too_many_arguments)]
pub fn modal_input(ui: &mut Ui, rect: egui::Rect, id: egui::Id, text: &mut String, password: bool, hint: &str, limit: usize) -> Response {
    modal_input_look(ui, rect, id, text, password, hint, limit, false)
}

/// [`modal_input`]; `flat` is the `.pw-row` field of the admin page's password dialog: no border and
/// the dialog's own `#1c1a19` for a face, the bevel starting at the box edge (measured: bevel rows
/// at the rectangle's top and bottom, nothing dark outside them), type 18 px.
#[allow(clippy::too_many_arguments)]
pub fn modal_input_look(ui: &mut Ui, rect: egui::Rect, id: egui::Id, text: &mut String, password: bool, hint: &str, limit: usize, flat: bool) -> Response {
    let focused = ui.memory(|m| m.has_focus(id));
    let border = if focused { Color32::from_rgb(16, 16, 16) } else { tok::BORDER };
    if flat {
        // `paint_bevel` sits inside a 2 px border; with none, the bevel starts at the box edge.
        let outer = rect.expand(tok::BORDER_W);
        ui.painter().rect_filled(rect, CornerRadius::same(7), tok::SURFACE);
        paint_bevel(ui, outer, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 9);
    } else {
        ui.painter().rect(rect, CornerRadius::same(7), tok::INSET, Stroke::new(tok::BORDER_W, border), egui::StrokeKind::Inside);
        paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 7);
    }
    if focused {
        ui.painter().rect_stroke(rect.expand(1.0), CornerRadius::same(8), Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Inside);
    }
    let bw = if flat { 0.0 } else { tok::BORDER_W };
    let inner = rect.shrink2(Vec2::new(bw + 0.6 * tok::REM, bw + 0.5 * tok::REM));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.visuals_mut().override_text_color = Some(tok::TEXT);
    child.visuals_mut().selection.bg_fill = Color32::from_rgb(0x0a, 0x3c, 0xb4);
    let edit = egui::TextEdit::singleline(text)
        .id(id)
        .font(FontId::proportional(if flat { 18.0 } else { tok::REM }))
        .frame(Frame::NONE)
        .margin(Margin::ZERO)
        .password(password)
        .char_limit(limit)
        .desired_width(inner.width());
    let r = child.add(edit);
    if text.is_empty() {
        // The browser's placeholder grey, painted by hand (egui lays its hint out two pixels low).
        crate::emoji::paint_text(ui.painter(), inner.left(), inner.center().y, hint, &FontId::proportional(tok::REM), Color32::from_rgb(0x75, 0x75, 0x75));
    }
    r
}

/// The foot: buttons right-aligned in one 44 px row, `.6rem` apart, in the order given. Returns the
/// one pressed.
pub fn modal_foot(ui: &mut Ui, buttons: &[(&str, Tone)]) -> Option<usize> {
    let font = FontId::proportional(tok::REM);
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), MODAL_CONTROL_H), Sense::hover());
    let widths: Vec<f32> = buttons
        .iter()
        .map(|(l, _)| crate::emoji::text_width(ui.painter(), l, &font, tok::TEXT) + 2.0 * (0.9 * tok::REM + tok::BORDER_W))
        .collect();
    let total = widths.iter().sum::<f32>() + 12.0 * buttons.len().saturating_sub(1) as f32;
    let look = Look { size: tok::REM, radius: 7, ..Look::SMALL };
    let mut x = row.right() - total;
    let mut pressed = None;
    for (i, (label, tone)) in buttons.iter().enumerate() {
        let r = egui::Rect::from_min_size(egui::pos2(x, row.top()), Vec2::new(widths[i], MODAL_CONTROL_H));
        if button_at_look(ui, r, label, look, *tone).clicked() {
            pressed = Some(i);
        }
        x += widths[i] + 12.0;
    }
    pressed
}

#[cfg(test)]
mod hover_tests {
    use super::*;
    use egui::{CursorIcon, Pos2, Rect};

    /// Three passes with the pointer at `at`, each drawing `add`; the cursor the last one asks the
    /// window for. Three, because egui hit-tests against the widgets of the pass BEFORE, and an
    /// area spends its first pass finding its size with nothing in it interactive.
    fn cursor_over(at: Pos2, add: impl Fn(&mut Ui)) -> CursorIcon {
        let ctx = egui::Context::default();
        ctx.add_plugin(HandCursor);
        let input = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
            events: vec![egui::Event::PointerMoved(at)],
            ..Default::default()
        };
        pass(&ctx, input(), &add);
        pass(&ctx, input(), &add);
        pass(&ctx, input(), &add)
    }

    /// One pass; egui insists that the font texture it hands out is taken or cleared.
    fn pass(ctx: &egui::Context, input: egui::RawInput, add: &impl Fn(&mut Ui)) -> CursorIcon {
        let mut out = ctx.run_ui(input, |ui| add(ui));
        out.textures_delta.clear();
        out.platform_output.cursor_icon
    }

    fn square() -> Rect {
        Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::splat(40.0))
    }

    const ON: Pos2 = Pos2::new(120.0, 120.0);
    const OFF: Pos2 = Pos2::new(400.0, 400.0);

    #[test]
    fn whatever_senses_a_click_gets_the_hand() {
        let button = |ui: &mut Ui| {
            ui.interact(square(), ui.id().with("b"), Sense::click());
        };
        assert_eq!(cursor_over(ON, button), CursorIcon::PointingHand);
        assert_eq!(cursor_over(OFF, button), CursorIcon::Default);
    }

    #[test]
    fn what_only_senses_hover_or_is_disabled_keeps_the_arrow() {
        assert_eq!(
            cursor_over(ON, |ui| {
                ui.interact(square(), ui.id().with("h"), Sense::hover());
            }),
            CursorIcon::Default
        );
        assert_eq!(
            cursor_over(ON, |ui| {
                ui.add_enabled_ui(false, |ui| {
                    ui.interact(square(), ui.id().with("d"), Sense::click());
                });
            }),
            CursorIcon::Default
        );
    }

    #[test]
    fn a_plain_surface_keeps_the_arrow_marked_or_as_large_as_the_window() {
        assert_eq!(
            cursor_over(ON, |ui| {
                no_hand(&ui.interact(square(), ui.id().with("ground"), Sense::click()));
            }),
            CursorIcon::Default
        );
        assert_eq!(
            cursor_over(ON, |ui| {
                ui.interact(ui.ctx().content_rect(), ui.id().with("backdrop"), Sense::click());
            }),
            CursorIcon::Default
        );
        // …and a button on such a surface is still a button.
        assert_eq!(
            cursor_over(ON, |ui| {
                no_hand(&ui.interact(Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0)), ui.id().with("body"), Sense::click()));
                ui.interact(square(), ui.id().with("b"), Sense::click());
            }),
            CursorIcon::PointingHand
        );
    }

    #[test]
    fn what_senses_a_drag_too_is_a_surface_unless_it_asks() {
        let body = |ui: &mut Ui| ui.interact(square(), ui.id().with("body"), Sense::click_and_drag());
        assert_eq!(
            cursor_over(ON, |ui| {
                body(ui);
            }),
            CursorIcon::Default
        );
        assert_eq!(cursor_over(ON, |ui| hand(&body(ui))), CursorIcon::PointingHand);
        // A button on a body: egui reports both as hovered, and the button decides.
        assert_eq!(
            cursor_over(ON, |ui| {
                ui.interact(Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0)), ui.id().with("body"), Sense::click_and_drag());
                ui.interact(square(), ui.id().with("b"), Sense::click());
            }),
            CursorIcon::PointingHand
        );
    }

    /// Every panel of the client is an `egui::Area`, and an area senses a click on its own ground.
    #[test]
    fn the_ground_of_an_area_is_not_a_button_and_a_button_in_it_is() {
        let panel = |button: bool| {
            move |ui: &mut Ui| {
                egui::Area::new(egui::Id::new("panel")).fixed_pos(Pos2::new(80.0, 80.0)).show(ui.ctx(), |ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(200.0), Sense::hover());
                    if button {
                        ui.interact(Rect::from_min_size(rect.min + Vec2::splat(20.0), Vec2::splat(40.0)), ui.id().with("b"), Sense::click());
                    }
                });
            }
        };
        assert_eq!(cursor_over(ON, panel(false)), CursorIcon::Default);
        assert_eq!(cursor_over(ON, panel(true)), CursorIcon::PointingHand);
        // …and beside the button, still on the panel, it is the arrow again.
        assert_eq!(cursor_over(Pos2::new(250.0, 250.0), panel(true)), CursorIcon::Default);
    }

    #[test]
    fn a_cursor_a_widget_chose_itself_is_left_alone() {
        assert_eq!(
            cursor_over(ON, |ui| {
                let r = ui.interact(square(), ui.id().with("field"), Sense::click());
                if r.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::Text);
                }
            }),
            CursorIcon::Text
        );
    }

    #[test]
    fn the_plain_list_does_not_outlive_its_pass() {
        let ctx = egui::Context::default();
        ctx.add_plugin(HandCursor);
        for _ in 0..3 {
            pass(&ctx, egui::RawInput::default(), &|ui: &mut Ui| {
                no_hand(&ui.interact(square(), ui.id().with("body"), Sense::click()));
            });
        }
        assert!(ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<egui::Id>>(plain_surfaces()).is_empty()));
    }

    #[test]
    fn one_rule_lifts_every_fill() {
        assert_eq!(hover_fill(tok::INSET), tok::HOVER);
        assert_eq!(hover_fill(tok::RAISED), tok::HOVER);
        assert_eq!(hover_fill(tok::PRIMARY), tok::PRIMARY_HOVER);
        // Any other fill gets lighter, never darker and never the same.
        for c in [tok::DANGER, tok::SEGMENT_ON, tok::DEEP_INSET, Color32::from_rgb(0x29, 0x27, 0x25)] {
            let h = hover_fill(c);
            assert!(h.r() > c.r() && h.g() > c.g() && h.b() > c.b(), "{c:?} -> {h:?}");
        }
    }
}
