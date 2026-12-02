//! Every `.pa-*` class of `client/src/ui/paSkin.ts` as a widget function.
//!
//! Geometry is the CSS box model at 1 rem = 20 px: `padding` inside, the 2 px border, and the
//! control bevel `inset 0 2px 0 <top>, inset 0 -3px 0 <bottom>`. Labels are shaped by pa-text so
//! emoji and any script work; each widget names itself to AccessKit.

use egui::{
    Align, Color32, CursorIcon, Frame, Layout, Margin, Pos2, Rect, Response, Role, Sense, Shadow,
    Shape, Stroke, TextureId, Ui, UiBuilder, Vec2, WidgetInfo, vec2,
};
use pa_text::{Align as TAlign, RichText};

use crate::draw::{bevel_box, flat_box, lighten};
use crate::host::TextHost;
use crate::tokens::*;
use crate::user_text::house_label;

/// Button variants of `.pa-b`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonKind {
    /// Plain.
    #[default]
    Normal,
    /// `.primary`.
    Primary,
    /// `.danger`.
    Danger,
}

/// Separator colour of list rows and the panel head (`#2c2a28`).
pub const SEPARATOR: Color32 = Color32::from_rgb(0x2c, 0x2a, 0x28);
/// `#d7d9da`, the close chip's glyph.
pub const CLOSE_GLYPH: Color32 = Color32::from_rgb(0xd7, 0xd9, 0xda);
/// `#2e2b28`, the hover fill of plain controls.
pub const HOVER_FILL: Color32 = Color32::from_rgb(0x2e, 0x2b, 0x28);
/// `#d42021`, the hover fill of the primary red.
pub const PRIMARY_HOVER: Color32 = Color32::from_rgb(0xd4, 0x20, 0x21);
/// `#f1d0d6`, text on the danger red.
pub const DANGER_TEXT: Color32 = Color32::from_rgb(0xf1, 0xd0, 0xd6);
/// Error text on the dark surface (`#f6cdd4`, dialog `error`).
pub const ERROR_TEXT: Color32 = Color32::from_rgb(0xf6, 0xcd, 0xd4);

/// The look of one bevelled button.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BtnLook {
    pub font: f32,
    pub pad: Vec2,
    pub radius: f32,
    pub fill: Color32,
    pub hover: Color32,
    pub text: Color32,
    pub top: Color32,
    pub bottom: Color32,
}

impl BtnLook {
    /// `.pa-b` (font 0.85 rem, padding 0.4/0.7 rem) or the dialog button (1 rem, 0.5/0.9 rem).
    pub(crate) fn of(kind: ButtonKind, dialog: bool) -> BtnLook {
        let (font, pad, radius) = if dialog {
            (20.0, vec2(18.0, 10.0), 0.35 * REM)
        } else {
            (17.0, vec2(14.0, 8.0), 0.35 * REM)
        };
        let (fill, hover, text, top, bottom) = match kind {
            ButtonKind::Normal => (INSET, HOVER_FILL, TEXT, BEVEL_TOP, BEVEL_BOTTOM),
            ButtonKind::Primary => (
                PRIMARY,
                PRIMARY_HOVER,
                Color32::WHITE,
                PRIMARY_TOP,
                PRIMARY_BOTTOM,
            ),
            ButtonKind::Danger => (
                DANGER,
                lighten(DANGER, 0.06),
                DANGER_TEXT,
                DANGER_TOP,
                DANGER_BOTTOM,
            ),
        };
        BtnLook {
            font,
            pad,
            radius,
            fill,
            hover,
            text,
            top,
            bottom,
        }
    }
}

/// The line box of one-line chrome text at `font` px: 1 em, which is what FS Pixel Sans gives by
/// itself (measured: 21 px at 21 px), stated as a number so it holds whatever the label contains.
///
/// With the font's own ("normal") line height the box follows the tallest font the line happens to
/// use, and an emoji, a symbol taken from a fallback font and plain letters all differ: a menu bar
/// came out with every button a different size (measured at 21 px: a 21 px line for `Audio`, 24 px
/// for the same label with an emoji in front). Every control that sizes itself from its label
/// passes this instead of 0, so the height is a property of the control and never of its glyphs.
/// A taller glyph is centred in the box and reaches into the padding.
pub(crate) fn chrome_line(font: f32) -> f32 {
    font.round()
}

/// Lays out, allocates, paints and names one bevelled button. `width` forces the outer width.
pub(crate) fn button_with(
    ui: &mut Ui,
    label: &str,
    look: &BtnLook,
    width: Option<f32>,
) -> Response {
    button_named(ui, label, label, look, width)
}

/// [`button_with`] whose AccessKit name differs from what is drawn (an icon-only button).
pub(crate) fn button_named(
    ui: &mut Ui,
    label: &str,
    name: &str,
    look: &BtnLook,
    width: Option<f32>,
) -> Response {
    let host = TextHost::of(ui.ctx());
    let enabled = ui.is_enabled();
    let color = if enabled {
        look.text
    } else {
        look.text.gamma_multiply(0.5)
    };
    let layout = host.layout(
        ui.ctx(),
        &RichText::plain(label),
        look.font,
        chrome_line(look.font),
        color,
        None,
        TAlign::Start,
    );
    let (tw, th) = layout.size();
    let natural = vec2(
        tw.ceil() + 2.0 * look.pad.x + 2.0 * BORDER_WIDTH,
        th.ceil() + 2.0 * look.pad.y + 2.0 * BORDER_WIDTH,
    );
    let size = vec2(width.unwrap_or(natural.x).max(natural.x), natural.y);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let mut fill = if resp.hovered() && enabled {
            look.hover
        } else {
            look.fill
        };
        if resp.is_pointer_button_down_on() && enabled {
            fill = fill.gamma_multiply(0.88);
        }
        if !enabled {
            fill = fill.gamma_multiply(0.7);
        }
        let p = ui.painter();
        bevel_box(p, rect, look.radius, fill, look.top, look.bottom);
        let at = Pos2::new(rect.center().x - tw / 2.0, rect.center().y - th / 2.0);
        host.paint(p, at, &layout, None);
        if resp.has_focus() && crate::draw::focus_visible(ui.ctx()) {
            crate::draw::focus_ring(p, rect, look.radius);
        }
    }
    resp
}

/// `.pa-b` (+ `.wide` with `wide = true`).
pub fn btn(ui: &mut Ui, label: &str, kind: ButtonKind, wide: bool) -> Response {
    if wide {
        let mut look = BtnLook::of(kind, false);
        look.pad = vec2(look.pad.x, 0.6 * REM);
        look.font = 20.0;
        let w = ui.available_width();
        button_with(ui, label, &look, Some(w))
    } else {
        button_with(ui, label, &BtnLook::of(kind, false), None)
    }
}

/// The outer width [`btn`] gives a plain `.pa-b` with this label, for a view that has to know
/// its row's width before it draws it (a box that shrink-wraps its toolbar).
pub fn btn_width(ui: &Ui, label: &str) -> f32 {
    let look = BtnLook::of(ButtonKind::Normal, false);
    let (tw, _) = TextHost::of(ui.ctx())
        .layout(
            ui.ctx(),
            &RichText::plain(label),
            look.font,
            chrome_line(look.font),
            look.text,
            None,
            TAlign::Start,
        )
        .size();
    tw.ceil() + 2.0 * look.pad.x + 2.0 * BORDER_WIDTH
}

/// `.pa-btn` (HUD icon button): 1.05 rem font, 0.5/0.8 rem padding; `on` underlines it in green.
pub fn icon_btn(ui: &mut Ui, icon: &str, tooltip: &str, on: bool) -> Response {
    let mut look = BtnLook::of(ButtonKind::Normal, false);
    look.font = 21.0;
    look.pad = vec2(0.8 * REM, 0.5 * REM);
    look.radius = 0.45 * REM;
    if on {
        look.text = Color32::WHITE;
    }
    let name = if tooltip.is_empty() { icon } else { tooltip };
    let resp = button_named(ui, icon, name, &look, None);
    if on && ui.is_rect_visible(resp.rect) {
        let r = resp.rect;
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(r.left() + 8.0, r.bottom() - 0.0),
                Pos2::new(r.right() - 8.0, r.bottom() + 3.0),
            ),
            2.0,
            LIVE,
        );
    }
    resp.widget_info(|| {
        let mut i = WidgetInfo::labeled(Role::Button, true, name);
        i.selected = Some(on);
        i
    });
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_ui(|ui| {
            house_label(ui, tooltip, 17.0, TEXT);
        })
    }
}

/// The `.pa-x` close chip.
pub fn close_chip(ui: &mut Ui) -> Response {
    // `width:1.7rem;height:1.7rem` is the content box: with the 2 px border the chip is 38 px.
    let side = 1.7 * REM + 2.0 * BORDER_WIDTH;
    let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Close"));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let color = if resp.hovered() {
        TEXT_BRIGHT
    } else {
        CLOSE_GLYPH
    };
    let fill = if resp.hovered() { HOVER_FILL } else { INSET };
    bevel_box(
        ui.painter(),
        rect,
        0.35 * REM,
        fill,
        BEVEL_TOP,
        BEVEL_BOTTOM,
    );
    // The cross is drawn, not typed: FS Pixel Sans has no U+2715 and a missing glyph in the one
    // widget that closes every panel is not acceptable.
    let c = rect.center() - vec2(0.0, 0.5);
    let r = 5.0;
    let stroke = Stroke::new(2.0, color);
    ui.painter()
        .line_segment([c + vec2(-r, -r), c + vec2(r, r)], stroke);
    ui.painter()
        .line_segment([c + vec2(-r, r), c + vec2(r, -r)], stroke);
    resp
}

/// `.pa-panel` as the popovers are: `max-height` on the panel, `overflow-y:auto`, and a head that is
/// `position:sticky;top:0`, so only the body scrolls and the title and close chip stay. It is
/// [`panel`]'s frame and head with the scroll area put round the body instead of round the
/// whole panel. `max_h` is the
/// panel's whole height limit (the popovers pass the window height less 4.7 rem), `scroll_y` forces
/// the scroll offset (pictures use it). Returns true when the close chip was pressed.
pub fn scroll_panel(
    ui: &mut Ui,
    id: &str,
    title: &str,
    max_h: f32,
    scroll_y: Option<f32>,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let frame = Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .corner_radius(PANEL_RADIUS)
        .shadow(Shadow {
            offset: [0, 12],
            blur: 28,
            spread: 0,
            color: egui::Color32::from_black_alpha(140),
        });
    let mut closed = false;
    let width = ui.available_width();
    let resp = frame.show(ui, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
        let head = Frame::new()
            .inner_margin(Margin {
                left: 17,
                right: 17,
                top: 15,
                bottom: 13,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 1.7 * REM + 2.0 * BORDER_WIDTH),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        crate::user_text::house_title(ui, title, 26.0, TEXT_BRIGHT);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if close_chip(ui).clicked() {
                                closed = true;
                            }
                        });
                    },
                );
            });
        // `border-bottom:2px solid #0a0908; box-shadow:inset 0 -1px 0 #2c2a28`.
        let r = head.response.rect;
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(r.left(), r.bottom() - 1.0),
                Pos2::new(r.right(), r.bottom()),
            ),
            0.0,
            SEPARATOR,
        );
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(r.left(), r.bottom()),
                Pos2::new(r.right(), r.bottom() + BORDER_WIDTH),
            ),
            0.0,
            BORDER,
        );
        ui.add_space(BORDER_WIDTH);
        let viewport = (max_h - (r.height() + BORDER_WIDTH)).max(60.0);
        // The original's scroll bar is a 10 px track (`#141312`) with a 6 px thumb (`#37342f`)
        // that takes its width from the panel: the content is 470 px wide, not 480.
        let scroll = &mut ui.style_mut().spacing.scroll;
        *scroll = egui::style::ScrollStyle::solid();
        scroll.bar_width = 6.0;
        scroll.bar_inner_margin = 2.0;
        scroll.bar_outer_margin = 2.0;
        scroll.dormant_background_opacity = 1.0;
        scroll.active_background_opacity = 1.0;
        scroll.interact_background_opacity = 1.0;
        scroll.dormant_handle_opacity = 1.0;
        scroll.active_handle_opacity = 1.0;
        scroll.interact_handle_opacity = 1.0;
        ui.visuals_mut().extreme_bg_color = DEEP_INSET;
        ui.visuals_mut().widgets.inactive.bg_fill = SEGMENT_ON;
        ui.visuals_mut().widgets.hovered.bg_fill = SEGMENT_ON;
        ui.visuals_mut().widgets.active.bg_fill = SEGMENT_ON;
        let mut area = egui::ScrollArea::vertical()
            .id_salt(id)
            .max_height(viewport)
            .auto_shrink([false, true]);
        if let Some(y) = scroll_y {
            area = area.vertical_scroll_offset(y);
        }
        // The track goes behind the bar, and only when there is something to scroll.
        let track = ui.painter().add(Shape::Noop);
        let out = area.show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin {
                    left: 18,
                    right: 18,
                    top: 17,
                    bottom: 20,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    body(ui);
                });
        });
        if out.content_size.y > out.inner_rect.height() {
            let r = out.inner_rect;
            ui.painter().set(
                track,
                Shape::rect_filled(
                    Rect::from_min_max(Pos2::new(r.right() - 10.0, r.top()), r.right_bottom()),
                    0.0,
                    DEEP_INSET,
                ),
            );
        }
    });
    // `inset 0 -3px 0 #030303`, inside the border and clear of the corners.
    let inner = resp.response.rect.shrink(BORDER_WIDTH);
    let inset = PANEL_RADIUS * 0.55;
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(inner.left() + inset, inner.bottom() - 3.0),
            Pos2::new(inner.right() - inset, inner.bottom()),
        ),
        0.0,
        PANEL_BEVEL_BOTTOM,
    );
    closed
}

/// `.pa-panel` with `.pa-head` (title, `.pa-x` close) and `.pa-body`; returns `true` if closed.
pub fn panel(ui: &mut Ui, title: &str, closable: bool, body: impl FnOnce(&mut Ui)) -> bool {
    let frame = Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .corner_radius(PANEL_RADIUS)
        .shadow(Shadow {
            offset: [0, 12],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(140),
        });
    let mut closed = false;
    // The width a caller gives is the CSS `width` (24 rem for a popover): the content box. The
    // 2 px border is outside it, so the panel is 4 px wider than that on screen.
    let width = ui.available_width();
    let resp = frame.show(ui, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
        let head = Frame::new()
            .inner_margin(Margin {
                left: 17,
                right: 17,
                top: 15,
                bottom: 13,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // The title is centred against the 38 px close chip (`align-items:center`).
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 1.7 * REM + 2.0 * BORDER_WIDTH),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        crate::user_text::house_title(ui, title, 26.0, TEXT_BRIGHT);
                        if closable {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if close_chip(ui).clicked() {
                                    closed = true;
                                }
                            });
                        }
                    },
                );
            });
        // `border-bottom:2px solid #0a0908; box-shadow:inset 0 -1px 0 #2c2a28`: the border is
        // below the padding (the head is 68 px, not 66), the lighter line is the padding's last.
        let r = head.response.rect;
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(r.left(), r.bottom() - 1.0),
                Pos2::new(r.right(), r.bottom()),
            ),
            0.0,
            SEPARATOR,
        );
        ui.painter().rect_filled(
            Rect::from_min_max(
                Pos2::new(r.left(), r.bottom()),
                Pos2::new(r.right(), r.bottom() + BORDER_WIDTH),
            ),
            0.0,
            BORDER,
        );
        ui.add_space(BORDER_WIDTH);
        Frame::new()
            .inner_margin(Margin {
                left: 18,
                right: 18,
                top: 17,
                bottom: 20,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                body(ui);
            });
    });
    // `inset 0 2px 0 #292725, inset 0 -3px 0 #030303`, inside the border, clear of the corners.
    let inner = resp.response.rect.shrink(BORDER_WIDTH);
    let inset = PANEL_RADIUS * 0.55;
    // No top strip: the sticky head sits over it with the panel's own colour, so the original
    // never shows `inset 0 2px 0 #292725` on a panel that has a head.
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(inner.left() + inset, inner.bottom() - 3.0),
            Pos2::new(inner.right() - inset, inner.bottom()),
        ),
        0.0,
        PANEL_BEVEL_BOTTOM,
    );
    closed
}

/// `.pa-seg`: segmented choice; returns the newly selected index if changed.
pub fn seg(ui: &mut Ui, options: &[&str], selected: usize) -> Option<usize> {
    seg_sized(
        ui,
        options,
        selected,
        19.0,
        19.0_f32.ceil() * 1.25 + 0.9 * REM,
        &[],
    )
}

/// [`seg`] with its own type size and segment height, for a panel that sets the strip tighter
/// than a form's (the Mumble tabs: 0.88 rem, padding 0.35 rem). `highlight` lists the segments
/// drawn in the highlight yellow while they are not the selected one ("something new in here").
pub fn seg_sized(
    ui: &mut Ui,
    options: &[&str],
    selected: usize,
    font: f32,
    seg_h: f32,
    highlight: &[usize],
) -> Option<usize> {
    if options.is_empty() {
        return None;
    }
    let host = TextHost::of(ui.ctx());
    let gap = 0.35 * REM;
    let pad = 0.25 * REM;
    let outer_w = ui.available_width();
    let n = options.len() as f32;
    let seg_w = ((outer_w - 2.0 * (pad + BORDER_WIDTH) - gap * (n - 1.0)) / n).max(8.0);
    let h = seg_h + 2.0 * (pad + BORDER_WIDTH);
    let (rect, _) = ui.allocate_exact_size(vec2(outer_w, h), Sense::hover());
    flat_box(ui.painter(), rect, 0.5 * REM, DEEP_INSET);
    let mut changed = None;
    for (i, label) in options.iter().enumerate() {
        let x = rect.left() + BORDER_WIDTH + pad + i as f32 * (seg_w + gap);
        let r = Rect::from_min_size(
            Pos2::new(x, rect.top() + BORDER_WIDTH + pad),
            vec2(seg_w, seg_h),
        );
        let resp = ui.interact(r, ui.scope_id().with(("pa-seg", i)), Sense::click());
        let on = i == selected;
        resp.widget_info(|| {
            let mut w = WidgetInfo::labeled(Role::RadioButton, true, *label);
            w.selected = Some(on);
            w
        });
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if on {
            ui.painter().rect_filled(r, 0.35 * REM, SEGMENT_ON);
            ui.painter().rect_filled(
                Rect::from_min_size(r.min + vec2(3.0, 0.0), vec2(r.width() - 6.0, 2.0)),
                0.0,
                Color32::from_white_alpha(36),
            );
            ui.painter().rect_filled(
                Rect::from_min_max(
                    Pos2::new(r.left() + 3.0, r.bottom() - 2.0),
                    Pos2::new(r.right() - 3.0, r.bottom()),
                ),
                0.0,
                Color32::from_black_alpha(90),
            );
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(r, 0.35 * REM, SEGMENT_ON.gamma_multiply(0.4));
        }
        let color = if on {
            Color32::WHITE
        } else if highlight.contains(&i) {
            HIGHLIGHT
        } else {
            MUTED
        };
        let layout = host.layout(
            ui.ctx(),
            &RichText::plain(*label),
            font,
            chrome_line(font),
            color,
            None,
            TAlign::Start,
        );
        let (w, th) = layout.size();
        host.paint(
            ui.painter(),
            Pos2::new(r.center().x - w / 2.0, r.center().y - th / 2.0),
            &layout,
            None,
        );
        if resp.clicked() && !on {
            changed = Some(i);
        }
    }
    changed
}

/// `.pa-chip` (off).
pub fn chip(ui: &mut Ui, text: &str) -> Response {
    chip_on(ui, text, false)
}

/// `.pa-chip`, with `.on` (primary red) when `on`.
pub fn chip_on(ui: &mut Ui, text: &str, on: bool) -> Response {
    let look = BtnLook {
        font: 17.0,
        pad: vec2(0.75 * REM, 0.35 * REM),
        radius: 0.4 * REM,
        fill: if on { PRIMARY } else { INSET },
        hover: if on { PRIMARY_HOVER } else { HOVER_FILL },
        text: if on { Color32::WHITE } else { MUTED },
        top: if on { PRIMARY_TOP } else { BEVEL_TOP },
        bottom: if on { PRIMARY_BOTTOM } else { BEVEL_BOTTOM },
    };
    let resp = button_with(ui, text, &look, None);
    resp.widget_info(|| {
        let mut w = WidgetInfo::labeled(Role::Button, true, text);
        w.selected = Some(on);
        w
    });
    resp
}

/// How a `.pa-menurow` is tinted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MenuRowKind {
    /// Plain.
    #[default]
    Normal,
    /// `.here` (the current zone): highlight yellow text.
    Here,
    /// `.danger`.
    Danger,
}

/// `.pa-menurow`.
pub fn menurow(ui: &mut Ui, label: &str, detail: Option<&str>) -> Response {
    menurow_kind(ui, label, detail, MenuRowKind::Normal)
}

/// `.pa-menurow` with a kind.
pub fn menurow_kind(ui: &mut Ui, label: &str, detail: Option<&str>, kind: MenuRowKind) -> Response {
    let host = TextHost::of(ui.ctx());
    let (fill, hover, text, top, bottom) = match kind {
        MenuRowKind::Normal => (RAISED, HOVER_FILL, TEXT, BEVEL_TOP, BEVEL_BOTTOM),
        MenuRowKind::Here => (RAISED, HOVER_FILL, HIGHLIGHT, BEVEL_TOP, BEVEL_BOTTOM),
        MenuRowKind::Danger => (
            DANGER,
            lighten(DANGER, 0.06),
            DANGER_TEXT,
            DANGER_TOP,
            DANGER_BOTTOM,
        ),
    };
    let main = host.layout(
        ui.ctx(),
        &RichText::plain(label),
        21.0,
        chrome_line(21.0),
        text,
        None,
        TAlign::Start,
    );
    let sub = detail.map(|d| {
        host.layout(
            ui.ctx(),
            &RichText::plain(d),
            16.0,
            chrome_line(16.0),
            DIM,
            None,
            TAlign::Start,
        )
    });
    let pad = vec2(0.75 * REM, 0.65 * REM);
    // 24 px of content, not the 21 px line: every row of the original starts with an emoji or a
    // symbol, whose font makes the line 24 px, so its rows are 54 px. One height for all of them.
    let content_h = 24.0;
    let h = content_h + 2.0 * pad.y + 2.0 * BORDER_WIDTH;
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    ui.add_space(0.5 * REM - ui.spacing().item_spacing.y);
    resp.widget_info(|| {
        let l = match detail {
            Some(d) => format!("{label} {d}"),
            None => label.to_owned(),
        };
        WidgetInfo::labeled(Role::Button, true, l)
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        bevel_box(
            p,
            rect,
            0.45 * REM,
            if resp.hovered() { hover } else { fill },
            top,
            bottom,
        );
        let inner = rect.shrink2(vec2(pad.x + BORDER_WIDTH, pad.y + BORDER_WIDTH));
        host.paint(
            p,
            Pos2::new(inner.left(), inner.center().y - main.size().1 / 2.0),
            &main,
            None,
        );
        if let Some(s) = sub {
            let (sw, sh) = s.size();
            host.paint(
                p,
                Pos2::new(inner.right() - sw, inner.center().y - sh / 2.0),
                &s,
                None,
            );
        }
        if resp.has_focus() && crate::draw::focus_visible(ui.ctx()) {
            crate::draw::focus_ring(p, rect, 0.45 * REM);
        }
    }
    resp
}

/// `.pa-list-row`: a horizontal row with a 1 px `#2c2a28` rule below; `selected` fills it inset.
pub fn list_row(ui: &mut Ui, selected: bool, body: impl FnOnce(&mut Ui)) -> Response {
    let idx = ui.painter().add(Shape::Noop);
    let width = ui.available_width();
    let out = ui.scope_builder(UiBuilder::new().sense(Sense::click()), |ui| {
        ui.set_width(width);
        Frame::new()
            .inner_margin(Margin::symmetric(3, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.x = 0.55 * REM;
                ui.horizontal(|ui| {
                    ui.set_min_height(1.0);
                    body(ui);
                });
            });
    });
    let rect = out.response.rect;
    let mut fill = Color32::TRANSPARENT;
    if selected {
        fill = INSET;
    } else if out.response.hovered() {
        fill = RAISED;
    }
    ui.painter().set(idx, Shape::rect_filled(rect, 0.0, fill));
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(rect.left(), rect.bottom() - 1.0),
            rect.right_bottom(),
        ),
        0.0,
        SEPARATOR,
    );
    out.response.widget_info(|| {
        let mut w = WidgetInfo::new(Role::GenericContainer);
        w.selected = Some(selected);
        w
    });
    out.response
}

/// `.pa-thumb` (an image swatch in the `.pa-assetgrid-item` frame; selected is green).
pub fn thumb(ui: &mut Ui, tex: TextureId, size: Vec2, selected: bool) -> Response {
    let pad = 0.3 * REM + BORDER_WIDTH;
    let (rect, resp) = ui.allocate_exact_size(size + vec2(2.0 * pad, 2.0 * pad), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if selected {
            p.rect_stroke(
                rect.expand(2.0),
                0.35 * REM + 2.0,
                Stroke::new(2.0, LIVE),
                egui::StrokeKind::Outside,
            );
        }
        flat_box(p, rect, 0.35 * REM, DEEP_INSET);
        if selected {
            p.rect_stroke(
                rect,
                0.35 * REM,
                Stroke::new(BORDER_WIDTH, LIVE),
                egui::StrokeKind::Inside,
            );
        }
        p.image(
            tex,
            Rect::from_min_size(rect.min + vec2(pad, pad), size),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    resp
}
