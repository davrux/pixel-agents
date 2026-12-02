//! The two full-window forms of the desktop shell, drawn to the stylesheets of
//! `client/src/screens/connection.ts` and `client/src/screens/signin.ts` (the same rules, one
//! `#pa-connect` / `#pa-signin` each): a 26 rem content box centred over `#141312`, a title, a hint,
//! labelled inputs, one error line, one wide button and, on the sign-in, the server line and three
//! text links.
//!
//! The geometry is the CSS box model at 1 rem = 20 px, stated as numbers because a stock egui
//! layout would drift by a pixel per row: the box is 580 px outside (520 content + 2 x 28 padding +
//! 2 x 2 border), a label is 16 px high, an input 49 px (21 px line + 2 x 12 padding + 2 x 2
//! border), a wide button 51 px (21 + 2 x 13 + 4) and a text link 29 px.

use std::sync::Arc;

use egui::{
    Align2, Area, Color32, Context, CornerRadius, CursorIcon, Frame, Id, Key, Margin, Order, Pos2,
    Rect, Response, Role, Sense, Shadow, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{RichText, TextHost, bevel_colored};
use pa_text::{Align as TAlign, Layout, SpanStyle};

use crate::controller::{Action, BootController, Field, FocusRequest, SignInMode};
use crate::strings;

/// `#f6cdd4`, the error line.
const ERROR: Color32 = pa_kit::ERROR_TEXT;
/// `#141312`, the backdrop of both screens.
const BACKDROP: Color32 = DEEP_INSET;
/// `#413d38`, the hover fill of the identity-provider button.
const OAUTH_HOVER: Color32 = Color32::from_rgb(0x41, 0x3d, 0x38);
/// `#525556`, the dot between the text links.
const SEPARATOR_DOT: Color32 = Color32::from_rgb(0x52, 0x55, 0x56);
/// `#757575`, Chromium's own placeholder grey.
const PLACEHOLDER: Color32 = Color32::from_rgb(0x75, 0x75, 0x75);

/// `width: 26rem` of the content box, and the padding, border and outer width that follow from it.
const CONTENT_W: f32 = 26.0 * REM;
const PAD_X: f32 = 1.4 * REM;
const PAD_TOP: f32 = 1.3 * REM;
const PAD_BOTTOM: f32 = 1.4 * REM;
/// The focus outline of both stylesheets: `outline: 3px solid #4998c0; outline-offset: 2px`.
const OUTLINE_W: f32 = 3.0;
const OUTLINE_OFFSET: f32 = 2.0;
/// `opacity` of a disabled input and of a disabled button.
const INPUT_DISABLED_OPACITY: f32 = 0.55;
const BUTTON_DISABLED_OPACITY: f32 = 0.6;
/// A disabled text link.
const LINK_DISABLED_OPACITY: f32 = 0.5;

fn field_id(f: Field) -> Id {
    Id::unique("pa-ui-boot/field").with(f)
}

/// The look of one full-width button: its fill, hover fill, text colour and bevel strips.
struct Wide {
    fill: Color32,
    hover: Color32,
    text: Color32,
    top: Color32,
    bottom: Color32,
}

/// The submit button: the primary red (`#c51a1b`, hover `#d42021`).
const PRIMARY_WIDE: Wide = Wide {
    fill: PRIMARY,
    hover: Color32::from_rgb(0xd4, 0x20, 0x21),
    text: Color32::WHITE,
    top: PRIMARY_TOP,
    bottom: PRIMARY_BOTTOM,
};

/// The identity-provider button: the raised segment surface, which leaves the red to the submit.
const OAUTH_WIDE: Wide = Wide {
    fill: SEGMENT_ON,
    hover: OAUTH_HOVER,
    text: TEXT,
    top: BEVEL_TOP,
    bottom: BEVEL_BOTTOM,
};

fn layout(
    ctx: &Context,
    text: &RichText,
    size: f32,
    line: f32,
    color: Color32,
    wrap: Option<f32>,
    align: TAlign,
) -> Arc<Layout> {
    TextHost::of(ctx).layout(ctx, text, size, line, color, wrap, align)
}

fn plain(ctx: &Context, text: &str, size: f32, line: f32, color: Color32) -> Arc<Layout> {
    layout(
        ctx,
        &RichText::plain(text),
        size,
        line,
        color,
        None,
        TAlign::Start,
    )
}

/// Where a box of the height the last frame measured sits when it is centred in `within`
/// (`align-items: center`), as a whole-pixel position for the Area and the part below a pixel,
/// which the caller adds as space above the box: an Area snaps its own position to whole pixels,
/// and rows inside these boxes sit at fractions of a pixel in the original.
pub(crate) fn centred_in(ctx: &Context, key: Id, within: Rect, width: f32) -> (Pos2, f32) {
    let height: f32 = ctx.data(|d| d.get_temp(key.with("height"))).unwrap_or(0.0);
    let top = within.top() + (within.height() - height) / 2.0;
    let left = within.left() + (within.width() - width) / 2.0;
    (Pos2::new(left.floor(), top.floor()), top - top.floor())
}

/// Remembers the height `centred_in` centres with next frame.
pub(crate) fn remember_height(ctx: &Context, key: Id, height: f32) {
    ctx.data_mut(|d| d.insert_temp(key.with("height"), height));
}

/// A full-screen backdrop that swallows input, and the box centred over it.
fn modal_box(ctx: &Context, id: &str, body: impl FnOnce(&mut Ui)) {
    let screen = ctx.content_rect();
    Area::new(Id::unique(id).with("backdrop"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            ui.painter().rect_filled(rect, 0.0, BACKDROP);
        });
    // `max-width: 92vw` on a box that is 580 px wide.
    let outer = (CONTENT_W + 2.0 * PAD_X + 2.0 * BORDER_WIDTH).min(screen.width() * 0.92);
    let key = Id::unique(id).with("box");
    let (pos, frac) = centred_in(ctx, key, screen, outer);
    Area::new(key)
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            ui.add_space(frac);
            let frame = Frame::new()
                .fill(SURFACE)
                .stroke(Stroke::new(BORDER_WIDTH, BORDER))
                .corner_radius(PANEL_RADIUS)
                .inner_margin(Margin {
                    left: PAD_X as i8,
                    right: PAD_X as i8,
                    top: PAD_TOP as i8,
                    bottom: PAD_BOTTOM as i8,
                })
                .shadow(Shadow {
                    offset: [0, 12],
                    blur: 28,
                    spread: 0,
                    color: Color32::from_black_alpha(140),
                });
            let r = frame.show(ui, |ui| {
                ui.set_width(outer - 2.0 * PAD_X - 2.0 * BORDER_WIDTH);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                body(ui);
            });
            remember_height(ctx, key, r.response.rect.height());
            // `inset 0 2px 0 #292725, inset 0 -3px 0 #030303`, short of the rounded corners.
            let inner = r.response.rect.shrink(BORDER_WIDTH);
            let inset = (PANEL_RADIUS - BORDER_WIDTH) * 0.55;
            let p = ui.painter();
            p.rect_filled(
                Rect::from_min_max(
                    Pos2::new(inner.left() + inset, inner.top()),
                    Pos2::new(inner.right() - inset, inner.top() + 2.0),
                ),
                0.0,
                PANEL_BEVEL_TOP,
            );
            p.rect_filled(
                Rect::from_min_max(
                    Pos2::new(inner.left() + inset, inner.bottom() - 3.0),
                    Pos2::new(inner.right() - inset, inner.bottom()),
                ),
                0.0,
                PANEL_BEVEL_BOTTOM,
            );
        });
}

/// A paragraph in lines of exactly `line` px, wrapped to the box (CSS `line-height`).
pub(crate) fn paragraph(ui: &mut Ui, text: &str, size: f32, line: f32, color: Color32) {
    let w = ui.available_width();
    let l = layout(
        ui.ctx(),
        &RichText::plain(text),
        size,
        line,
        color,
        Some(w),
        TAlign::Start,
    );
    let lines = (l.size().1 / line).round().max(1.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, lines * line), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, ui.is_enabled(), text));
    TextHost::of(ui.ctx()).paint(ui.painter(), rect.min, &l, None);
}

/// `h1` and `.hint`: 1.4 rem title (28 px, 600, spaced 0.3 px; the house font has one weight, so the bold is the
/// browser's synthetic one) with 0.3 rem under it, then the 0.9 rem hint at
/// line height 1.4 with 1.1 rem under it.
fn heading(ui: &mut Ui, title: &str, hint: &str) {
    tracked(
        ui,
        title,
        Spaced {
            embolden: true,
            ..Spaced::new(28.0, TEXT_BRIGHT, 0.3)
        },
    );
    ui.add_space(0.3 * REM);
    paragraph(ui, hint, 18.0, 18.0 * 1.4, MUTED);
    ui.add_space(1.1 * REM);
}

/// How [`tracked`] sets its text: type size and line box, colour, the space after each glyph,
/// centred in the row or `indent` px in from its left, uppercased, and with the synthetic bold.
#[derive(Clone, Copy)]
pub(crate) struct Spaced {
    pub size: f32,
    pub line: f32,
    pub color: Color32,
    pub tracking: f32,
    pub centred: bool,
    pub indent: f32,
    pub upper: bool,
    pub embolden: bool,
}

impl Spaced {
    /// A plain run of `size` px in `color` with the line box equal to the size.
    pub(crate) fn new(size: f32, color: Color32, tracking: f32) -> Spaced {
        Spaced {
            size,
            line: size,
            color,
            tracking,
            centred: false,
            indent: 0.0,
            upper: false,
            embolden: false,
        }
    }
}

/// Text drawn glyph by glyph with `tracking` px after each, optionally uppercased:
/// `letter-spacing` and `text-transform: uppercase`. The strings are the code's own and ASCII, so there is no shaping to
/// lose by cutting them into characters.
pub(crate) fn tracked(ui: &mut Ui, text: &str, look: Spaced) {
    let Spaced {
        size,
        line,
        color,
        tracking,
        centred,
        indent,
        upper,
        embolden,
    } = look;
    let ctx = ui.ctx().clone();
    let host = TextHost::of(&ctx);
    let shown = if upper {
        text.to_uppercase()
    } else {
        text.to_owned()
    };
    let glyphs: Vec<(Arc<Layout>, f32)> = shown
        .chars()
        .map(|c| {
            let l = plain(&ctx, &c.to_string(), size, line, color);
            let w = l.size().0;
            (l, w + tracking)
        })
        .collect();
    let width: f32 = glyphs.iter().map(|(_, w)| w).sum();
    let avail = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(avail, line), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, ui.is_enabled(), text));
    let mut x = if centred {
        rect.left() + (avail - width) / 2.0
    } else {
        rect.left() + indent
    };
    for (l, adv) in &glyphs {
        host.paint(ui.painter(), Pos2::new(x, rect.top()), l, None);
        if embolden {
            // Synthetic bold: the face has one weight, so the browser thickens the regular one.
            host.paint(ui.painter(), Pos2::new(x + 1.0, rect.top()), l, None);
        }
        x += adv;
    }
}

/// `label`: 0.78 rem, tracked uppercase, in `#818586`, 2 px in from the box and 0.35 rem above its
/// input; every label after the first is 0.9 rem below the input before it.
fn field_label(ui: &mut Ui, text: &str, first: bool) {
    if !first {
        ui.add_space(0.9 * REM);
    }
    tracked(
        ui,
        text,
        Spaced {
            line: 16.0,
            indent: 2.0,
            upper: true,
            ..Spaced::new(15.6, DIM, 1.0)
        },
    );
    ui.add_space(0.35 * REM);
}

/// Whether the focus came from the keyboard (`:focus-visible` on a button): a pointer press turns
/// it off, a navigation key on.
fn keyboard_focus(ctx: &Context) -> bool {
    let id = Id::unique("pa-ui-boot/keyboard-focus");
    let mut on = ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    ctx.input(|i| {
        for e in &i.events {
            match e {
                egui::Event::PointerButton { pressed: true, .. } | egui::Event::Touch { .. } => {
                    on = false;
                }
                egui::Event::Key {
                    key: Key::Tab | Key::Enter | Key::Space,
                    pressed: true,
                    ..
                } => on = true,
                _ => {}
            }
        }
    });
    ctx.data_mut(|d| d.insert_temp(id, on));
    on
}

/// `:focus-visible { outline: 3px solid #4998c0; outline-offset: 2px }` around `rect`.
fn outline(ui: &Ui, rect: Rect, radius: f32) {
    ui.painter().rect_stroke(
        rect.expand(OUTLINE_OFFSET),
        CornerRadius::from(radius + OUTLINE_OFFSET),
        Stroke::new(OUTLINE_W, LINK),
        StrokeKind::Outside,
    );
}

/// One text input (`input`: 1.05 rem, 0.6 / 0.7 rem padding, the control bevel, radius 0.35 rem).
/// Applies the controller's focus request once per `seq`, and reports Enter.
#[allow(clippy::too_many_arguments)]
fn input(
    ui: &mut Ui,
    c_focus: Option<FocusRequest>,
    which: Field,
    label: &str,
    placeholder: &str,
    password: bool,
    max_utf16: Option<usize>,
    value: &mut String,
) -> bool {
    const FONT: f32 = 21.0;
    const PAD: egui::Vec2 = vec2(0.7 * REM, 0.6 * REM);
    let id = field_id(which);
    let enabled = ui.is_enabled();
    let radius = 0.35 * REM;
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(
        vec2(w, FONT + 2.0 * PAD.y + 2.0 * BORDER_WIDTH),
        Sense::hover(),
    );
    if !enabled {
        ui.set_opacity(INPUT_DISABLED_OPACITY);
    }
    pa_kit::bevel(ui.painter(), rect, radius, INSET);
    let font = egui::FontId::new(FONT, egui::FontFamily::Proportional);
    let row_h = ui.fonts_mut(|f| f.row_height(&font));
    let edit_rect =
        Rect::from_center_size(rect.center(), vec2(w - 2.0 * (BORDER_WIDTH + PAD.x), row_h));
    let mut edit = egui::TextEdit::singleline(value)
        .id(id)
        .password(password)
        .frame(egui::Frame::NONE)
        .margin(Margin::ZERO)
        .desired_width(edit_rect.width())
        .font(font)
        .text_color(TEXT)
        .interactive(enabled);
    if let Some(m) = max_utf16 {
        edit = edit.char_limit(m);
    }
    let mut child = ui.new_child(UiBuilder::new().max_rect(edit_rect));
    let out = edit.show(&mut child);
    let resp = out.response.clone();
    if value.is_empty() && !placeholder.is_empty() {
        // `::placeholder`: drawn here rather than as the editor's hint, whose colour the editor
        // brightens.
        ui.painter().text(
            edit_rect.left_center(),
            Align2::LEFT_CENTER,
            placeholder,
            egui::FontId::new(FONT, egui::FontFamily::Proportional),
            PLACEHOLDER,
        );
    }
    if let Some(m) = max_utf16 {
        pa_kit::truncate_utf16(value, m);
    }
    ui.ctx().accesskit_node_builder(id, |n| n.set_label(label));
    if resp.has_focus() {
        outline(ui, rect, radius);
    }
    if let Some(req) = c_focus.filter(|r| r.field == which) {
        let seen_id = id.with("focus-seq");
        let seen: u64 = ui.data(|d| d.get_temp(seen_id)).unwrap_or(0);
        if seen != req.seq {
            ui.data_mut(|d| d.insert_temp(seen_id, req.seq));
            resp.request_focus();
            if req.select {
                let mut state = out.state;
                let len = value.chars().count();
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(len),
                    )));
                state.store(ui.ctx(), id);
            }
        }
    }
    resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

/// `.err`: 0.9 rem in `#f6cdd4`, at least 1.2 rem tall so the form does not jump, 0.55 rem below
/// the input and 2 px in from the box.
fn error_line(ui: &mut Ui, text: &str) {
    ui.add_space(0.55 * REM);
    let width = ui.available_width() - 4.0;
    let l = layout(
        ui.ctx(),
        &RichText::plain(text),
        18.0,
        18.0,
        ERROR,
        Some(width),
        TAlign::Start,
    );
    let lines = if text.is_empty() {
        1.0
    } else {
        (l.size().1 / 18.0).round().max(1.0)
    };
    let h = (lines * 18.0).max(1.2 * REM);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    if !text.is_empty() {
        resp.widget_info(|| WidgetInfo::labeled(Role::Alert, true, text));
        TextHost::of(ui.ctx()).paint(ui.painter(), rect.min + vec2(2.0, 0.0), &l, None);
    }
}

/// A full-width button (`button`, `.oauth`): 1.05 rem, 0.65 rem padding, radius 0.45 rem,
/// `margin-top` supplied by the caller. Disabled it is at 60 % opacity.
fn wide_button(ui: &mut Ui, label: &str, look: &Wide, enabled: bool) -> Response {
    const FONT: f32 = 21.0;
    let radius = 0.45 * REM;
    let w = ui.available_width();
    let h = FONT + 2.0 * 0.65 * REM + 2.0 * BORDER_WIDTH;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        // Only this button fades; the rows below it are drawn at full strength.
        let mut painter = ui.painter().clone();
        if !enabled {
            painter.set_opacity(BUTTON_DISABLED_OPACITY);
        }
        let fill = if enabled && resp.hovered() {
            look.hover
        } else {
            look.fill
        };
        bevel_colored(&painter, rect, radius, fill, look.top, look.bottom);
        let l = plain(ui.ctx(), label, FONT, FONT, look.text);
        let (tw, th) = l.size();
        TextHost::of(ui.ctx()).paint(
            &painter,
            Pos2::new(rect.center().x - tw / 2.0, rect.center().y - th / 2.0),
            &l,
            None,
        );
        if enabled && resp.has_focus() && keyboard_focus(ui.ctx()) {
            outline(ui, rect, radius);
        }
    }
    resp
}

/// A text link (`.alt button`): underlined `#4998c0`, 0.85 rem, 0.3 / 0.4 rem padding; `#f1efec` on
/// hover and at half opacity disabled. Placed at `x` within a row `h` tall.
fn link_at(ui: &mut Ui, id: Id, rect: Rect, text: &str, enabled: bool) -> Response {
    let resp = ui.interact(rect, id, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    let hot = enabled && resp.hovered();
    if hot {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let color = if hot { TEXT } else { LINK };
    let l = plain(ui.ctx(), text, 17.0, 17.0, color);
    let (w, h) = l.size();
    let at = Pos2::new(rect.left() + 0.4 * REM, rect.center().y - h / 2.0);
    let mut painter = ui.painter().clone();
    if !enabled {
        painter.multiply_opacity(LINK_DISABLED_OPACITY);
    }
    TextHost::of(ui.ctx()).paint(&painter, at, &l, None);
    // `text-decoration: underline` sits a pixel under the baseline of this font.
    painter.hline(
        at.x..=at.x + w,
        at.y + h.ceil() - 1.0,
        Stroke::new(1.0, color),
    );
    if enabled && resp.has_focus() && keyboard_focus(ui.ctx()) {
        outline(ui, rect, 0.0);
    }
    resp
}

/// The sign-in's link row: `toggle · Change server · Developer tools`, centred, the first two
/// disabled while a request is in flight.
fn links_row(ui: &mut Ui, toggle: &str, busy: bool, out: &mut Vec<Action>) {
    const H: f32 = 17.0 + 2.0 * 0.3 * REM;
    let ctx = ui.ctx().clone();
    let width_of = |t: &str| plain(&ctx, t, 17.0, 17.0, LINK).size().0 + 2.0 * 0.4 * REM;
    let dot_w = plain(&ctx, "·", 17.0, 17.0, SEPARATOR_DOT).size().0;
    let sep_gap = 0.2 * REM;
    let items = [toggle, strings::CHANGE_SERVER, strings::DEVELOPER_TOOLS];
    let widths: Vec<f32> = items.iter().map(|t| width_of(t)).collect();
    let total: f32 = widths.iter().sum::<f32>() + 2.0 * (dot_w + 2.0 * sep_gap);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::hover());
    let mut x = row.left() + (row.width() - total) / 2.0;
    let actions = [Action::ToggleMode, Action::ChangeServer, Action::DevTools];
    for (i, text) in items.iter().enumerate() {
        let rect = Rect::from_min_size(Pos2::new(x, row.top()), vec2(widths[i], H));
        let enabled = ui.is_enabled() && (i == 2 || !busy);
        let id = Id::unique("pa-ui-boot/link").with(i);
        let resp = link_at(ui, id, rect, text, enabled);
        let resp = if i == 2 {
            resp.on_hover_text(strings::DEVELOPER_TOOLS_TITLE)
        } else {
            resp
        };
        if enabled && resp.clicked() {
            out.push(actions[i].clone());
        }
        x += widths[i];
        if i < 2 {
            x += sep_gap;
            let l = plain(&ctx, "·", 17.0, 17.0, SEPARATOR_DOT);
            let h = l.size().1;
            TextHost::of(&ctx).paint(
                ui.painter(),
                Pos2::new(x, row.center().y - h / 2.0),
                &l,
                None,
            );
            x += dot_w + sep_gap;
        }
    }
}

/// UI-03: the connection screen.
pub fn connection(ctx: &Context, c: &mut BootController) -> Vec<Action> {
    let mut out = Vec::new();
    let busy = c.connection.busy;
    let focus = c.focus;
    let error = c.connection.error.clone();
    let mut enter = false;
    modal_box(ctx, "pa-ui-boot/connection", |ui| {
        heading(ui, strings::CONNECT_TITLE, strings::CONNECT_HINT);
        field_label(ui, strings::CONNECT_LABEL, true);
        ui.add_enabled_ui(!busy, |ui| {
            enter = input(
                ui,
                focus,
                Field::Server,
                strings::CONNECT_LABEL,
                strings::CONNECT_PLACEHOLDER,
                false,
                None,
                &mut c.drafts.server,
            );
        });
        error_line(ui, &error);
        ui.add_space(1.1 * REM);
        let label = if busy {
            strings::CONNECT_BUSY
        } else {
            strings::CONNECT_BUTTON
        };
        let go = wide_button(ui, label, &PRIMARY_WIDE, !busy).clicked() && !busy;
        if go || (enter && !busy) {
            out.push(Action::Connect);
        }
    });
    out
}

/// UI-05, UI-89: the sign-in overlay, in the element order of the TS screen.
pub fn sign_in(ctx: &Context, c: &mut BootController) -> Vec<Action> {
    let mut out = Vec::new();
    let mode = c.sign_in.mode.clone();
    let text = strings::mode_text(&mode);
    let busy = c.sign_in.busy;
    let focus = c.focus;
    let error = c.sign_in.error.clone();
    let provider = c
        .sign_in
        .provider
        .clone()
        .filter(|_| mode != SignInMode::Totp);
    let pairing = c.sign_in.pairing;
    let waiting = c.sign_in.waiting_for_provider;
    let origin = c.origin.clone().unwrap_or_default();
    let mut enter = false;
    modal_box(ctx, "pa-ui-boot/sign-in", |ui| {
        heading(ui, text.title, text.hint);
        if let Some(label) = &provider {
            let name = if pairing {
                strings::PROVIDER_CANCEL.to_owned()
            } else {
                strings::provider_button(label)
            };
            // Left enabled while waiting for the browser: there it is the Cancel button.
            let on = !busy || waiting;
            if wide_button(ui, &name, &OAUTH_WIDE, on).clicked() && on {
                out.push(Action::Provider);
            }
            // `.oauth` margin-bottom 0.2 rem, then `.or` margin 0.85 rem above and 0.1 rem below.
            ui.add_space(0.2 * REM + 0.85 * REM);
            tracked(
                ui,
                strings::OR_SIGN_IN_WITH_PASSWORD,
                Spaced {
                    line: 15.0,
                    centred: true,
                    upper: true,
                    ..Spaced::new(14.4, DIM, 1.0)
                },
            );
            ui.add_space(0.1 * REM);
        }
        // The labels stay as they are while a request is in flight; the inputs go to 55 %.
        let row = |ui: &mut Ui,
                   first: bool,
                   which: Field,
                   label: &str,
                   placeholder: &str,
                   password: bool,
                   max_utf16: Option<usize>,
                   value: &mut String| {
            field_label(ui, label, first);
            ui.add_enabled_ui(!busy, |ui| {
                input(
                    ui,
                    focus,
                    which,
                    label,
                    placeholder,
                    password,
                    max_utf16,
                    value,
                )
            })
            .inner
        };
        if mode == SignInMode::Totp {
            enter |= row(
                ui,
                true,
                Field::Code,
                strings::LABEL_CODE,
                strings::PLACEHOLDER_CODE,
                false,
                Some(16),
                &mut c.drafts.code,
            );
        } else {
            enter |= row(
                ui,
                true,
                Field::Login,
                strings::LABEL_LOGIN,
                strings::PLACEHOLDER_LOGIN,
                false,
                Some(32),
                &mut c.drafts.login,
            );
            enter |= row(
                ui,
                false,
                Field::Password,
                strings::LABEL_PASSWORD,
                text.password_placeholder,
                true,
                None,
                &mut c.drafts.password,
            );
            if mode == SignInMode::Register {
                enter |= row(
                    ui,
                    false,
                    Field::AdminToken,
                    strings::LABEL_ADMIN_TOKEN,
                    strings::PLACEHOLDER_ADMIN_TOKEN,
                    true,
                    None,
                    &mut c.drafts.admin_token,
                );
            }
        }
        error_line(ui, &error);
        ui.add_space(1.1 * REM);
        let label = if busy { text.submit_busy } else { text.submit };
        let go = wide_button(ui, label, &PRIMARY_WIDE, !busy).clicked() && !busy;
        if go || (enter && !busy) {
            out.push(Action::Submit);
        }
        // `.server`: 0.9 rem above, 0.8 rem, centred, the origin in `#adb0b2` (the original sets it
        // in a monospace `code`, which the house font has no counterpart of).
        ui.add_space(0.9 * REM);
        let mut line = RichText::default();
        line.push(text.server_line, SpanStyle::default());
        line.push(
            origin.clone(),
            SpanStyle {
                color: Some([0xad, 0xb0, 0xb2, 0xff]),
                ..SpanStyle::default()
            },
        );
        let l = layout(ui.ctx(), &line, 16.0, 22.0, DIM, None, TAlign::Start);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        let name = format!("{}{origin}", text.server_line);
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &name));
        let (lw, _) = l.size();
        TextHost::of(ui.ctx()).paint(
            ui.painter(),
            Pos2::new(rect.center().x - lw / 2.0, rect.top()),
            &l,
            None,
        );
        // `.alt`: 0.35 rem above the links.
        ui.add_space(0.35 * REM);
        links_row(ui, text.toggle, busy, &mut out);
    });
    out
}
