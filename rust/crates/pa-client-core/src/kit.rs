//! The house look for every surface: the tokens of AGENTS.md § "UI — one look for all chrome",
//! the font, and the widgets every panel is built from (`.pa-btn`, `.pa-panel` + head/body/close,
//! `.pa-b` primary/danger, `.pa-seg`, `.pa-chip`, `.pa-menurow`, `.pa-list-row`).
//!
//! **Reuse these; never hand-roll a colour or a frame.** A panel that needs something new adds it
//! here, so the look stays one look. Colours are the CSS tokens verbatim, so a canvas tint or a
//! sprite tint names the same hex as its CSS counterpart did.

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
    pub const REM: f32 = 16.0;
    pub const BUTTON_RADIUS: u8 = 6;
    pub const PANEL_RADIUS: u8 = 10;
}

const FS_PIXEL_SANS: &[u8] = include_bytes!("../../pa-client/assets/fonts/FSPixelSansUnicode-Regular.ttf");
/// Noto Sans Symbols (text presentation, OFL — `LICENSE-symbols.txt`): the chrome's icons that
/// neither FS Pixel Sans nor egui's own fonts carry (✕ ⚙ ✎ ● ☐ …), which a browser found in the
/// system fonts. The same two files the native template ships.
const SYMBOLS: &[u8] = include_bytes!("../../pa-client/assets/fonts/NotoSansSymbols-Text.ttf");
const SYMBOLS2: &[u8] = include_bytes!("../../pa-client/assets/fonts/NotoSansSymbols2-Text.ttf");

/// Install the font and the style on a context. Call once per context.
pub fn install(ctx: &egui::Context) {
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
    ctx.set_fonts(fonts);

    let mut style = (*ctx.global_style()).clone();
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(12.0)),
        (TextStyle::Body, FontId::proportional(15.0)),
        (TextStyle::Button, FontId::proportional(15.0)),
        (TextStyle::Heading, FontId::proportional(18.0)),
        (TextStyle::Monospace, FontId::monospace(14.0)),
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
    // Both themes get the house look: there is no light mode.
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}

/// The bevel of a control: `inset 0 2px 0 <top>, inset 0 -3px 0 <bottom>`, painted over a rect.
pub fn paint_bevel(ui: &Ui, rect: egui::Rect, top: Color32, bottom: Color32, radius: u8) {
    let p = ui.painter();
    let r = rect.shrink(tok::BORDER_W);
    let rr = radius.saturating_sub(2) as f32;
    p.line_segment(
        [r.left_top() + Vec2::new(rr, 1.0), r.right_top() + Vec2::new(-rr, 1.0)],
        Stroke::new(2.0, top),
    );
    p.line_segment(
        [
            r.left_bottom() + Vec2::new(rr, -1.5),
            r.right_bottom() + Vec2::new(-rr, -1.5),
        ],
        Stroke::new(3.0, bottom),
    );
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
    let mut b = egui::Button::new(label.into().color(tok::TEXT_BRIGHT))
        .fill(fill)
        .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
        .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS));
    if wide {
        b = b.min_size(Vec2::new(ui.available_width(), 0.0));
    }
    let r = ui.add(b);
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

/// `.pa-list-row`: a selectable row in a list.
pub fn list_row(ui: &mut Ui, selected: bool, add: impl FnOnce(&mut Ui)) -> Response {
    let fr = Frame::new()
        .fill(if selected { tok::SEGMENT_ON } else { tok::INSET })
        .stroke(Stroke::new(tok::BORDER_W, tok::BORDER))
        .corner_radius(CornerRadius::same(tok::BUTTON_RADIUS))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    fr.response.interact(Sense::click())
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
    ui.add(
        egui::Button::new(RichText::new("✕").color(tok::MUTED))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .min_size(Vec2::splat(22.0)),
    )
    .on_hover_text("Close")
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
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::new((id, "backdrop")))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.painter()
                .rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(140));
            ui.allocate_rect(screen, Sense::click());
        });
    let mut pressed = None;
    egui::Window::new(title)
        .id(egui::Id::new(id))
        .order(egui::Order::Foreground)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(panel_frame())
        .show(ctx, |ui| {
            ui.set_width(22.0 * tok::REM);
            Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.label(RichText::new(title).size(17.0).color(tok::TEXT_BRIGHT));
                ui.add_space(8.0);
                ui.label(RichText::new(message).color(tok::TEXT));
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (i, (label, tone)) in buttons.iter().enumerate().rev() {
                        if button(ui, *label, *tone).clicked() {
                            pressed = Some(i);
                        }
                    }
                });
            });
        });
    if pressed.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !buttons.is_empty() {
        pressed = Some(buttons.len() - 1);
    }
    pressed
}
