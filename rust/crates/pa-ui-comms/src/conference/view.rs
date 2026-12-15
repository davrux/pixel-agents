//! The full call window, painted into rectangles the way the original's stylesheet lays it out
//! (`ConferenceUI.ts`, the `#pa-conf` block of its CSS): the head, the page-filling grid or the
//! focus stage with its filmstrip, the side panel (Chat / People), the control bar and the three
//! popovers over it (reactions, camera background, devices). Every size is the stylesheet's own
//! (`rem` is [`tok::REM`] = 20 px) and every colour its own hex, so a number here can be found in
//! that CSS. Theatre (the focused picture alone) is the same window with the chrome taken away.

use pa_client_core::egui::{
    self, Color32, CornerRadius, FontId, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use pa_client_core::emoji;
use pa_client_core::kit::{self, tok};

use egui::text::{LayoutJob, TextFormat};

use super::machine::CallKind;
use super::media::{Device, Participant, REACTIONS, TileInfo, initials};
use super::ui::{Act, FILTERS, Popover, Side, Textures, badge_for, participant, reactions_fx};
use super::{ActiveCall, Conference, remember_volume};
use crate::audio_settings::SharedAudio;
use crate::look::{self, Pen};

const REM: f32 = tok::REM;
/// The side panel (`--side-w`, 17 rem).
const SIDE_W: f32 = 17.0 * REM;
/// The head: 0.6 rem padding twice, a 28 px title line and the 2 px border.
const HEAD_H: f32 = 54.0;
/// The bar: 0.6 rem padding twice, 70 px buttons, the 2 px border on top.
const BAR_H: f32 = 96.0;
/// The filmstrip (`#pa-conf.focus-mode #pa-conf-stage`, 8.5 rem).
const STRIP_H: f32 = 8.5 * REM;
const GAP: f32 = 8.0;
const PAD: f32 = 8.0;
/// `#f1efec`: the window's text.
const TEXT: Color32 = Color32::from_rgb(0xf1, 0xef, 0xec);
/// `#2c2a28`: the hairline under the head, over the bar and between People rows.
const HAIR: Color32 = Color32::from_rgb(0x2c, 0x2a, 0x28);
/// `#d7d9da`: the initials in a placeholder.
const INITIALS: Color32 = Color32::from_rgb(0xd7, 0xd9, 0xda);
/// `#f1d0d6`: the label of Leave.
const LEAVE_TEXT: Color32 = Color32::from_rgb(0xf1, 0xd0, 0xd6);
/// `#757575`: a placeholder's grey.
/// How much of the glyph colour the pixel beside a stem takes in the title's fake bold.
const TITLE_EDGE: f32 = 0.45;
const PLACEHOLDER: Color32 = Color32::from_rgb(0x75, 0x75, 0x75);

fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

/// A box edge as the browser snaps it to the device pixel.
fn snap(r: Rect) -> Rect {
    Rect::from_min_max(pos2(r.min.x.round(), r.min.y.round()), pos2(r.max.x.round(), r.max.y.round()))
}

/// Text with `spacing` px after every character (`letter-spacing`), not upper-cased. Returns the width.
fn spaced_plain(painter: &egui::Painter, x: f32, cy: f32, text: &str, f: &FontId, color: Color32, spacing: f32) -> f32 {
    emoji::record_text(painter, x, cy, text, f);
    let mut cx = x;
    for ch in text.chars() {
        cx += emoji::paint_text(painter, cx, cy, &ch.to_string(), f, color) + spacing;
    }
    cx - x
}

/// A tooltip, except while the probe photographs: a native `title` never shows in the reference.
trait Tip {
    fn tip(self, text: &str) -> Self;
}

impl Tip for egui::Response {
    fn tip(self, text: &str) -> Self {
        if emoji::ALT_TEXT.load(std::sync::atomic::Ordering::Relaxed) { self } else { self.on_hover_text(text) }
    }
}

/// An inset bevel of `top_w` / `bottom_w` rows over a rounded box (`inset 0 2px 0 a, inset 0 -2px 0 b`),
/// row by row like [`kit::bevel_shapes`], whose widths are the buttons' 2 and 3.
#[allow(clippy::too_many_arguments)]
fn bevel_w(ui: &Ui, rect: Rect, inset: f32, top: Color32, top_w: f32, bottom: Color32, bottom_w: f32, radius: u8) {
    let r = rect.shrink(inset);
    let rad = (radius as f32 - inset).max(0.0);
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
    let mut shapes = Vec::new();
    for (color, w, from_top) in [(top, top_w, true), (bottom, bottom_w, false)] {
        for k in 0..((rad + w).ceil() as i32 + 1) {
            let yc = if from_top { r.top() + k as f32 + 0.5 } else { r.bottom() - k as f32 - 0.5 };
            let Some((l, rr)) = span(yc) else { continue };
            let mut row = |x0: f32, x1: f32| {
                if x1 - x0 > 0.01 {
                    shapes.push(egui::Shape::rect_filled(Rect::from_min_max(pos2(x0, yc - 0.5), pos2(x1, yc + 0.5)), 0, color));
                }
            };
            match span(if from_top { yc - w } else { yc + w }) {
                None => row(l, rr),
                Some((sl, sr)) => {
                    row(l, sl);
                    row(sr, rr);
                }
            }
        }
    }
    ui.painter().extend(shapes);
}

/// `a` over `bg` at `alpha`: an element under `opacity`.
fn over(a: Color32, bg: Color32, alpha: f32) -> Color32 {
    let m = |x: u8, y: u8| (f32::from(x) * alpha + f32::from(y) * (1.0 - alpha)).round() as u8;
    Color32::from_rgb(m(a.r(), bg.r()), m(a.g(), bg.g()), m(a.b(), bg.b()))
}

/// A string centred on `cx` with its vertical centre on `cy`.
fn text_centred(ui: &Ui, cx: f32, cy: f32, s: &str, size: f32, color: Color32, alpha: f32) {
    let w = look::width(ui, s, size);
    look::text_dim(ui, cx - w / 2.0, cy, s, size, color, alpha);
}

/// The shadow of a panel (`0 12px 28px rgba(0,0,0,.55)`), only where the box is not.
fn panel_shadow(ui: &Ui, rect: Rect) {
    let shape = kit::gaussian_shadow(rect, vec2(0.0, 12.0), 28.0, 140);
    let painter = ui.painter();
    let big = 10_000.0;
    for outside in [
        Rect::from_min_max(pos2(-big, -big), pos2(big, rect.top())),
        Rect::from_min_max(pos2(-big, rect.bottom()), pos2(big, big)),
        Rect::from_min_max(pos2(-big, rect.top()), pos2(rect.left(), rect.bottom())),
        Rect::from_min_max(pos2(rect.right(), rect.top()), pos2(big, rect.bottom())),
    ] {
        painter.with_clip_rect(outside).add(shape.clone());
    }
}

/// A `.pa-conf-pop` panel: surface, 2 px border, 0.6 rem corners, the panel bevel and its shadow.
fn pop_panel(ui: &Ui, rect: Rect) {
    panel_shadow(ui, rect);
    ui.painter()
        .rect(rect, CornerRadius::same(tok::PANEL_RADIUS), tok::SURFACE, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
    kit::paint_bevel(ui, rect, tok::PANEL_BEVEL_TOP, tok::PANEL_BEVEL_BOTTOM, tok::PANEL_RADIUS);
}

/// How a button of the bar or a popover is lit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Plain,
    On,
    Leave,
}

impl Look {
    fn colors(self) -> (Color32, Color32, Color32, Color32) {
        match self {
            Look::Plain => (tok::RAISED, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, TEXT),
            Look::On => (tok::PRIMARY, tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM, Color32::WHITE),
            Look::Leave => (tok::DANGER, tok::DANGER_TOP, tok::DANGER_BOTTOM, LEAVE_TEXT),
        }
    }
}

/// One button of the control bar: 4.9 x 3.5 rem, the icon in a 1.6 rem box over a 0.72 rem label.
/// `dim` is `.off` (`opacity: .5`).
#[allow(clippy::too_many_arguments)]
fn bar_button(ui: &mut Ui, rect: Rect, icon: &str, glyph: bool, label: &str, look: Look, dim: bool, id: &str) -> egui::Response {
    let resp = ui.interact(rect, Id::new(("pa-conf-bar", id)), Sense::click());
    let (mut fill, mut top, mut bottom, mut ink) = look.colors();
    fill = kit::fill_for(&resp, fill);
    let alpha = if dim { 0.5 } else { 1.0 };
    if dim {
        let bg = tok::SURFACE;
        fill = over(fill, bg, alpha);
        top = over(top, bg, alpha);
        bottom = over(bottom, bg, alpha);
        ink = over(ink, bg, alpha);
    }
    let border = if dim { over(tok::BORDER, tok::SURFACE, alpha) } else { tok::BORDER };
    ui.painter().rect(rect, CornerRadius::same(9), fill, Stroke::new(tok::BORDER_W, border), StrokeKind::Inside);
    kit::paint_bevel(ui, rect, top, bottom, 9);
    // The content column is centred: a 32 px icon box, 3.2 px, a 14.4 px label.
    let col_top = rect.top() + tok::BORDER_W + (rect.height() - 2.0 * tok::BORDER_W - (32.0 + 3.2 + 14.4)) / 2.0;
    let cx = rect.center().x;
    let icon_cy = col_top + 16.0 + 0.5;
    if glyph {
        text_centred(ui, cx, icon_cy, icon, 29.0, ink, 1.0);
    } else {
        text_centred(ui, cx + 0.5, icon_cy, icon, 23.0, ink, alpha);
    }
    let lbl_cy = col_top + 32.0 + 3.2 + 7.2 - 1.0;
    let f = font(14.4);
    let w = emoji::text_width(ui.painter(), label, &f, ink) + 0.2 * label.chars().count() as f32;
    spaced_plain(ui.painter(), cx - w / 2.0, lbl_cy, label, &f, ink, 0.2);
    resp
}

/// The square overlay buttons of the focused tile (`.pa-conf-spot-ctl button`): 2.4 rem.
fn spot_button(ui: &mut Ui, rect: Rect, icon: &str, glyph: bool, on: bool, id: &str) -> egui::Response {
    let resp = ui.interact(rect, Id::new(("pa-conf-spot", id)), Sense::click());
    let (fill, top, bottom, ink) = if on {
        (kit::fill_for(&resp, tok::PRIMARY), tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM, Color32::WHITE)
    } else {
        (if resp.hovered() { tok::HOVER } else { tok::INSET }, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, TEXT)
    };
    ui.painter().rect(rect, CornerRadius::same(7), fill, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
    kit::paint_bevel(ui, rect, top, bottom, 7);
    text_centred(ui, rect.center().x, rect.center().y, icon, if glyph { 29.0 } else { 23.0 }, ink, 1.0);
    resp
}

// ---- the window --------------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub(super) fn full_window(
    ctx: &egui::Context,
    conf: &mut Conference,
    call: &mut ActiveCall,
    tex: &Textures,
    audio: &SharedAudio,
    kind: CallKind,
    now: f64,
    acts: &mut Vec<Act>,
) {
    let screen = ctx.content_rect();
    // Esc pops exactly one level: a popover, then theatre, then the focus (CONFERENCE-101).
    if !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        if conf.ui.popover.is_some() {
            conf.ui.popover = None;
        } else if conf.ui.theater {
            conf.ui.theater = false;
        } else if conf.ui.focus.is_some() {
            conf.ui.focus = None;
        }
    }
    egui::Area::new(Id::new("pa-conf"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.painter().rect_filled(screen, CornerRadius::ZERO, tok::SURFACE);
            // Swallow clicks on the window's background so they never reach the world.
            let bg = ui.interact(screen, Id::new("pa-conf-bg"), Sense::click_and_drag());
            if conf.ui.focus.is_none() || !conf.tiles.iter().any(|t| Some(&t.key) == conf.ui.focus.as_ref()) {
                conf.ui.theater = false;
            }
            let theater = conf.ui.theater;
            let focused = conf.ui.focus.clone().and_then(|f| conf.tiles.iter().find(|t| t.key == f).cloned());
            let head = Rect::from_min_size(screen.min, vec2(screen.width(), HEAD_H));
            let bar_box = Rect::from_min_max(pos2(screen.left(), screen.bottom() - BAR_H), screen.max);
            let body_top = if theater { screen.top() } else { head.bottom() };
            let body_bottom = if theater { screen.bottom() } else { bar_box.top() };
            let side = conf.ui.side_open.then(|| {
                Rect::from_min_max(pos2(screen.right() - SIDE_W, body_top), pos2(screen.right(), body_bottom))
            });
            let main = Rect::from_min_max(
                pos2(screen.left(), body_top),
                pos2(side.map_or(screen.right(), |s| s.left()), body_bottom),
            );
            ui.painter().rect_filled(main, CornerRadius::ZERO, tok::DEEP_INSET);
            if !theater {
                header(ui, head, conf, kind, acts);
            }
            stage(ui, main, conf, tex, focused.as_ref(), theater, now);
            if let Some(s) = side {
                side_panel(ui, s, conf, call, audio);
            }
            let bar_rect = control_bar(ui, bar_box, main, conf, call, kind, theater, acts);
            popovers(ui, bar_rect, conf, call, theater);
            if let Some((t, _)) = &conf.toast {
                toast(ui, main, t, theater);
            }
            reactions_fx(ui, main, conf, now);
            // A click on nothing closes a popover (`root.addEventListener('click')`): the toggles and
            // the popover's own controls are handled where they are drawn.
            if bg.clicked() && conf.ui.popover.is_some() {
                conf.ui.popover = None;
            }
        });
}

fn header(ui: &mut Ui, r: Rect, conf: &Conference, kind: CallKind, acts: &mut Vec<Act>) {
    let p = ui.painter();
    // `border-bottom: 2px` and `inset 0 -1px 0 #2c2a28`.
    p.rect_filled(Rect::from_min_max(pos2(r.left(), r.bottom() - 2.0), pos2(r.right(), r.bottom())), 0, tok::BORDER);
    p.rect_filled(Rect::from_min_max(pos2(r.left(), r.bottom() - 3.0), pos2(r.right(), r.bottom() - 2.0)), 0, HAIR);
    let title = if conf.title.is_empty() {
        match kind {
            CallKind::Monitor => "\u{1F4F9} Monitor".to_owned(),
            CallKind::Area => "\u{1F4F9} Meeting area".to_owned(),
        }
    } else {
        format!("\u{1F4F9} {}", conf.title)
    };
    let cy = r.top() + 26.0;
    // The camera emoji is drawn once (the browser's fake bold does not touch a colour picture), the
    // words grow by a pixel on every side.
    let f = font(24.0);
    let ink = Color32::from_rgb(0xf5, 0xf3, 0xf0);
    let name = title.trim_start_matches("\u{1F4F9} ");
    let ew = emoji::paint_text(p, 17.0, cy, "\u{1F4F9} ", &f, ink) + 0.6;
    let nx = 17.0 + ew;
    for (dx, dy, k) in [(-1.0, 0.0, TITLE_EDGE), (1.0, 0.0, TITLE_EDGE), (0.0, -1.0, TITLE_EDGE), (0.0, 1.0, TITLE_EDGE)] {
        spaced_plain(p, nx + dx, cy + dy, name, &f, ink.gamma_multiply(k), 0.3);
    }
    let tw = spaced_plain(p, nx, cy, name, &f, ink, 0.3);
    let w = ew + tw;
    let n = conf.people;
    let sub = format!("\u{b7} {n} {}", if n == 1 { "person" } else { "people" });
    look::text(ui, 17.0 + w + 12.0, cy, &sub, 17.0, tok::DIM);
    let status = conf.state.status();
    let color = if conf.state.error.is_some() { Color32::from_rgb(0xf2, 0xa1, 0xa1) } else { tok::LIVE };
    let mut right = r.right() - 17.0;
    look::text_right(ui, right, cy + 1.0, &status, 17.0, color);
    right -= look::width(ui, &status, 17.0) + 9.6;
    if kind == CallKind::Area {
        let b = Rect::from_min_size(pos2(right - 38.0, r.top() + 8.0), vec2(38.0, 38.0));
        let resp = ui.interact(b, Id::new("pa-conf-min"), Sense::click());
        look::button_paint_fill(ui, Pen::default(), b, "\u{1F5D5}", 17.0, 7, kit::fill_for(&resp, tok::INSET));
        if resp.tip("Minimize").clicked() {
            acts.push(Act::Minimize);
        }
    }
}

// ---- the stage -----------------------------------------------------------------------------------

/// The grid: the column count that makes a 16:9 tile widest (`layoutGrid`), then the browser's wrap
/// of fixed-width tiles in a centred flex row. Returns the tile width and the tiles per row.
pub fn grid_dims(n: usize, w: f32, h: f32) -> (f32, usize) {
    let (w, h) = (w - 2.0 * PAD, h - 2.0 * PAD);
    let mut best = 0.0f32;
    for cols in 1..=n.max(1) {
        let rows = n.max(1).div_ceil(cols);
        let tw = ((w - GAP * (cols as f32 - 1.0)) / cols as f32).min((h - GAP * (rows as f32 - 1.0)) / rows as f32 * 16.0 / 9.0);
        if tw > best {
            best = tw;
        }
    }
    let tw = best.floor().max(120.0);
    let cap = (((w + GAP) / (tw + GAP)).floor() as usize).max(1);
    (tw, cap)
}

fn stage(ui: &mut Ui, main: Rect, conf: &mut Conference, tex: &Textures, focused: Option<&TileInfo>, theater: bool, now: f64) {
    let tiles = conf.tiles.clone();
    if tiles.is_empty() {
        if conf.state.connected {
            look::text(ui, main.center().x - look::width(ui, "Nobody is here yet.", 17.0) / 2.0, main.center().y, "Nobody is here yet.", 17.0, tok::DIM);
        }
        return;
    }
    let mut clicked: Option<String> = None;
    let mut double = false;
    if let Some(f) = focused {
        let others: Vec<&TileInfo> = tiles.iter().filter(|t| t.key != f.key).collect();
        let strip = !theater && !others.is_empty() && !conf.ui.strip_hidden;
        let focus_area = Rect::from_min_max(main.min, pos2(main.right(), main.bottom() - if strip { STRIP_H } else { 0.0 }));
        let pad = if theater { 0.0 } else { PAD };
        let r = focus_area.shrink(pad);
        let resp = tile(ui, conf, tex, f, r, true, theater, badge_for(conf, f, now), "focused");
        if resp.double_clicked() {
            double = true;
        }
        // The overlay buttons: ▦ the grid, 👥 the filmstrip, ⛶ the theatre.
        let n = if theater { 1 } else { 3 };
        let ctl_w = n as f32 * 48.0 + (n as f32 - 1.0) * 7.0;
        let mut x = focus_area.right() - 11.0 - ctl_w;
        let y = focus_area.top() + 11.0;
        if !theater {
            if spot_button(ui, Rect::from_min_size(pos2(x, y), vec2(48.0, 48.0)), "\u{25A6}", true, false, "ungrid")
                .tip("Back to the grid (Esc)")
                .clicked()
            {
                conf.ui.focus = None;
            }
            x += 55.0;
            if spot_button(ui, Rect::from_min_size(pos2(x, y), vec2(48.0, 48.0)), "\u{1F465}", false, false, "collapse")
                .tip("Show / hide participants")
                .clicked()
            {
                conf.ui.strip_hidden = !conf.ui.strip_hidden;
            }
            x += 55.0;
        }
        if spot_button(ui, Rect::from_min_size(pos2(x, y), vec2(48.0, 48.0)), "\u{26F6}", true, theater, "theater")
            .tip("Fullscreen \u{2014} just the picture (Esc to come back)")
            .clicked()
        {
            conf.ui.theater = !theater;
        }
        if strip {
            let area = Rect::from_min_max(pos2(main.left(), main.bottom() - STRIP_H), main.max);
            let th = STRIP_H - 2.0 * PAD;
            let tw = th * 16.0 / 9.0;
            let total = others.len() as f32 * (tw + GAP) - GAP;
            let mut x = if total <= area.width() - 2.0 * PAD { area.center().x - total / 2.0 } else { area.left() + PAD };
            for t in others {
                let rect = Rect::from_min_size(pos2(x, area.top() + PAD), vec2(tw, th));
                if tile(ui, conf, tex, t, rect, false, false, badge_for(conf, t, now), &t.key).clicked() {
                    clicked = Some(t.key.clone());
                }
                x += tw + GAP;
            }
        }
    } else {
        let (tw, cap) = grid_dims(tiles.len(), main.width(), main.height());
        let th = tw * 9.0 / 16.0;
        let rows = tiles.len().div_ceil(cap);
        let total_h = rows as f32 * (th + GAP) - GAP;
        let inner_h = main.height() - 2.0 * PAD;
        // `align-content: safe center`: centred unless that would push the first row off the top.
        let mut y = main.top() + PAD + ((inner_h - total_h) / 2.0).max(0.0);
        for row in tiles.chunks(cap) {
            let row_w = row.len() as f32 * (tw + GAP) - GAP;
            let mut x = main.left() + PAD + ((main.width() - 2.0 * PAD - row_w) / 2.0).max(0.0);
            for t in row {
                let rect = Rect::from_min_size(pos2(x, y), vec2(tw, th));
                if tile(ui, conf, tex, t, rect, false, false, badge_for(conf, t, now), &t.key).clicked() {
                    clicked = Some(t.key.clone());
                }
                x += tw + GAP;
            }
            y += th + GAP;
        }
    }
    if double {
        conf.ui.focus = None;
        conf.ui.theater = false;
    } else if let Some(k) = clicked {
        conf.ui.focus = Some(k);
    }
}

/// One `.pa-conf-tile`: a picture (cover for a camera, contain for a screen, a mirrored local
/// camera) or a black "camera off" screen, with the placeholder circle, the name, the mic-off
/// badge and a reaction badge. `outer` is the layout box and may be fractional; the browser snaps
/// its edges to the pixel.
#[allow(clippy::too_many_arguments)]
fn tile(
    ui: &mut Ui,
    conf: &Conference,
    tex: &Textures,
    t: &TileInfo,
    outer: Rect,
    focused: bool,
    theater: bool,
    badge: Option<&str>,
    id: &str,
) -> egui::Response {
    let resp = ui.interact(snap(outer), Id::new(("pa-conf-tile", id)), Sense::click());
    let r = snap(outer);
    let p = ui.painter().with_clip_rect(ui.clip_rect());
    let part = participant(conf, t);
    let name = if t.local { "You".to_owned() } else { part.map_or_else(|| t.identity.clone(), |p| p.name.clone()) };
    let cam_on = t.screen || part.is_some_and(|p| p.camera);
    let picture = tex.get(&t.key).filter(|_| cam_on);
    let speaking = !t.screen && part.is_some_and(|p| p.speaking);
    // `.camoff` is only ever put on a tile whose camera was published and then muted; the engine
    // reports a flag per person, so the viewer's own tile (which always publishes) is the one that
    // gets it, and a remote without a picture keeps the grey surface.
    let camoff = t.local && !cam_on && picture.is_none();
    let (radius, border) = if theater && focused { (0, 0.0) } else { (8u8, tok::BORDER_W) };
    let fill = if t.screen || camoff || (theater && focused) || picture.is_some() {
        Color32::BLACK
    } else {
        tok::INSET
    };
    let border_color = if t.screen || speaking { tok::PRIMARY } else { tok::BORDER };
    p.rect(r, CornerRadius::same(radius), fill, Stroke::new(border, border_color), StrokeKind::Inside);
    if !camoff && !t.screen && !speaking && !theater {
        kit::paint_bevel(ui, r, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 8);
    }
    if speaking {
        p.rect_stroke(r.shrink(2.0), CornerRadius::same(6), Stroke::new(2.0, tok::PRIMARY_TOP), StrokeKind::Inside);
    } else if t.screen {
        p.rect_stroke(r.expand(1.0), CornerRadius::same(9), Stroke::new(1.0, tok::PRIMARY_TOP), StrokeKind::Inside);
    }
    let media = r.shrink(border);
    if let Some((h, [w, hh])) = picture {
        let (iw, ih) = (w as f32, hh as f32);
        let mut uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let mut dst = media;
        let (ra, ia) = (media.width() / media.height(), iw / ih);
        if t.screen || focused {
            // contain: never cropped
            dst = if ia > ra {
                Rect::from_center_size(media.center(), vec2(media.width(), media.width() / ia))
            } else {
                Rect::from_center_size(media.center(), vec2(media.height() * ia, media.height()))
            };
        } else if ia > ra {
            let f = ra / ia;
            uv = Rect::from_min_max(pos2((1.0 - f) / 2.0, 0.0), pos2((1.0 + f) / 2.0, 1.0));
        } else {
            let f = ia / ra;
            uv = Rect::from_min_max(pos2(0.0, (1.0 - f) / 2.0), pos2(1.0, (1.0 + f) / 2.0));
        }
        if t.local && !t.screen {
            uv = Rect::from_min_max(pos2(uv.max.x, uv.min.y), pos2(uv.min.x, uv.max.y));
        }
        p.image(h, dst, uv, Color32::WHITE);
    } else {
        // `.pa-conf-ph`: 3.4 rem round, the deep inset with a border and the bevel.
        let oc = outer.center();
        let c = pos2((oc.x - 34.0).round() + 34.0, (oc.y - 34.0).round() + 34.0);
        let ph = Rect::from_center_size(c, vec2(68.0, 68.0));
        p.circle_filled(c, 34.0, tok::BORDER);
        p.circle_filled(c, 32.0, tok::DEEP_INSET);
        ui.painter().extend(kit::bevel_shapes(ph, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 34));
        text_centred(ui, c.x, c.y, &initials(&name), 24.0, INITIALS, 1.0);
    }
    // The name, `0 0 3px #000` twice around it.
    let (nx, nb, size) = if theater && focused { (16.0, 14.0, 20.0) } else { (7.0, 6.0, 16.0) };
    let label = if t.screen { format!("\u{1F5A5} {name}") } else { name };
    let (x, cy) = (media.left() + nx, media.bottom() - nb - size / 2.0);
    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
        look::text(ui, x + dx, cy + dy, &label, size, Color32::BLACK.gamma_multiply(0.30));
    }
    look::text(ui, x, cy, &label, size, Color32::WHITE);
    if !t.screen && part.is_some_and(|p| p.mic_muted) {
        let w = look::width(ui, "\u{1F6AB}", 22.0);
        look::text(ui, media.right() - 7.0 - w, media.top() + 7.0 + 11.0, "\u{1F6AB}", 22.0, Color32::WHITE);
    }
    if let Some(e) = badge {
        look::text(ui, media.left() + 8.0, media.top() + 8.0 + 16.0, e, 32.0, Color32::WHITE);
    }
    resp
}

// ---- the side panel ------------------------------------------------------------------------------

fn side_panel(ui: &mut Ui, r: Rect, conf: &mut Conference, call: &mut ActiveCall, audio: &SharedAudio) {
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::ZERO, tok::SURFACE);
    p.rect_filled(Rect::from_min_size(r.min, vec2(2.0, r.height())), 0, tok::BORDER);
    let inner = Rect::from_min_max(pos2(r.left() + 2.0, r.top()), r.max);
    // The tabs: 0.35 rem padding on the deep inset, a 2 px rule under.
    let tabs = Rect::from_min_size(inner.min, vec2(inner.width(), 66.0));
    p.rect_filled(tabs, 0, tok::DEEP_INSET);
    p.rect_filled(Rect::from_min_max(pos2(tabs.left(), tabs.bottom() - 2.0), pos2(tabs.right(), tabs.bottom())), 0, tok::BORDER);
    let bw = (inner.width() - 14.0 - 7.0) / 2.0;
    for (i, (side, icon, label)) in [(Side::Chat, "\u{1F4AC}", "Chat"), (Side::People, "\u{1F465}", "People")].into_iter().enumerate() {
        let b = Rect::from_min_size(pos2(inner.left() + 7.0 + i as f32 * (bw + 7.0), tabs.top() + 7.0), vec2(bw, 50.0));
        let resp = ui.interact(b, Id::new(("pa-conf-tab", i)), Sense::click());
        let on = conf.ui.side == side;
        let br = snap(b);
        if on {
            ui.painter().rect_filled(br, CornerRadius::same(7), tok::SEGMENT_ON);
            bevel_w(ui, br, 0.0, over(Color32::WHITE, tok::SEGMENT_ON, 0.14), 2.0, over(Color32::BLACK, tok::SEGMENT_ON, 0.35), 2.0, 7);
        } else if resp.hovered() {
            ui.painter().rect_filled(br, CornerRadius::same(7), tok::HOVER);
        }
        let ink = if on { Color32::WHITE } else { tok::MUTED };
        let tw = look::width(ui, label, 19.0);
        let total = 32.0 + 6.0 + tw;
        let x0 = b.center().x - total / 2.0;
        text_centred(ui, x0 + 16.0, b.center().y + 1.0, icon, 23.0, ink, 1.0);
        look::text(ui, x0 + 38.0, b.center().y, label, 19.0, ink);
        if resp.clicked() && !on {
            conf.ui.side = side;
            if side == Side::Chat {
                conf.ui.focus_chat = true;
            }
        }
    }
    let body = Rect::from_min_max(pos2(inner.left(), tabs.bottom()), inner.max);
    match conf.ui.side {
        Side::Chat => chat_panel(ui, body, conf, call),
        Side::People => people_panel(ui, body, conf, call, audio),
    }
}

fn chat_panel(ui: &mut Ui, body: Rect, conf: &mut Conference, call: &mut ActiveCall) {
    conf.ui.chat_unread = false;
    let input = Rect::from_min_max(pos2(body.left(), body.bottom() - 44.0), body.max);
    let log = Rect::from_min_max(body.min, pos2(body.right(), input.top()));
    let offset = chrono::Local::now().offset().local_minus_utc() as f64 * 1000.0;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(log).layout(egui::Layout::top_down(egui::Align::Min)));
    child.set_clip_rect(log);
    kit::pa_scroll(&mut child, "pa-conf-chatlog", log.height(), [false, false], 0.0, false, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 5.0);
        ui.add_space(10.5);
        let w = ui.available_width() - 24.0;
        for l in &conf.chat {
            let mins = (((l.at + offset) / 60_000.0).floor() as i64).rem_euclid(24 * 60);
            let ts = format!("{:02}:{:02}", mins / 60, mins % 60);
            let name = format!("{}:", l.from);
            let ts_w = look::width(ui, &ts, 15.088);
            let name_w = 23.0f32.max(look::width(ui, &name, 18.4) + 1.0);
            let space = look::width(ui, " ", 18.4);
            let lead = ts_w + space + name_w + space;
            let mut job = LayoutJob::default();
            job.wrap.max_width = w;
            job.append(
                &l.text,
                lead,
                TextFormat { font_id: font(18.4), color: TEXT, line_height: Some(24.84), ..Default::default() },
            );
            let galley = ui.painter().layout_job(job);
            let h = galley.size().y.max(24.84);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
            let x = row.left() + 12.0;
            look::text(ui, x, row.top() + 12.5, &ts, 15.088, tok::DIM);
            kit::paint_bold_tracked(ui.painter(), x + ts_w + space + 1.0, row.top() + 11.0, &name, &font(18.4), tok::LINK, 0.3);
            let h0 = galley.rows.first().map_or(18.4, |r| r.height());
            ui.painter().galley(pos2(x, row.top() + 15.4 - h0 / 2.0), galley, TEXT);
        }
        if conf.chat.is_empty() {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.84), Sense::hover());
            look::text(ui, row.left() + 12.0, row.center().y, "No messages yet.", 18.4, tok::DIM);
        }
        ui.add_space(10.0);
    });
    // The input: no border but the 2 px rule above it, the surface and its 2 px highlight.
    let p = ui.painter();
    p.rect_filled(input, 0, tok::INSET);
    p.rect_filled(Rect::from_min_size(input.min, vec2(input.width(), 2.0)), 0, tok::BORDER);
    p.rect_filled(Rect::from_min_size(input.min + vec2(0.0, 2.0), vec2(input.width(), 2.0)), 0, tok::BEVEL_TOP);
    let field = Rect::from_min_max(pos2(input.left() + 12.0, input.top() + 2.0 + 11.0), pos2(input.right() - 12.0, input.bottom() - 11.0));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(field).layout(egui::Layout::left_to_right(egui::Align::Center)));
    c.visuals_mut().override_text_color = Some(tok::TEXT);
    let r = c.add(
        egui::TextEdit::singleline(&mut conf.ui.chat_input)
            .id(Id::new("pa-conf-chatin"))
            .char_limit(500)
            .font(font(20.0))
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .desired_width(field.width()),
    );
    if conf.ui.chat_input.is_empty() {
        look::text(ui, field.left(), field.center().y, "Message the meeting\u{2026}", 20.0, PLACEHOLDER);
    }
    if std::mem::take(&mut conf.ui.focus_chat) {
        r.request_focus();
    }
    if r.has_focus() || conf.ui.chat_ring {
        // Chromium's focus ring: a white line, a dark one and the dark one over the box's own edge.
        let rr = input;
        ui.painter().rect_stroke(rr.expand(1.0), CornerRadius::same(3), Stroke::new(2.0, Color32::from_rgb(16, 16, 16)), StrokeKind::Inside);
        ui.painter().rect_stroke(rr.expand(2.0), CornerRadius::same(4), Stroke::new(1.0, Color32::WHITE), StrokeKind::Inside);
    }
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        let text = conf.ui.chat_input.trim().to_owned();
        conf.ui.chat_input.clear();
        if !text.is_empty()
            && let Some(c) = call.0.as_mut()
        {
            c.send_chat(&text);
        }
        r.request_focus();
    }
}

/// A `button` of the People list: the inset surface, 2 px border, bevel, 0.35 rem corners.
fn small_button(ui: &mut Ui, rect: Rect, id: Id, label: &str, size: f32, enabled: bool, muted: bool) -> egui::Response {
    let resp = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let a = if enabled { 1.0 } else { 0.4 };
    let bg = tok::SURFACE;
    let c = |x: Color32| if enabled { x } else { over(x, bg, a) };
    let fill = if enabled && resp.hovered() { tok::HOVER } else { tok::INSET };
    let border = if muted { Color32::from_rgb(0x7c, 0x26, 0x34) } else { tok::BORDER };
    ui.painter().rect(rect, CornerRadius::same(7), c(fill), Stroke::new(tok::BORDER_W, c(border)), StrokeKind::Inside);
    kit::paint_bevel(ui, rect, c(tok::BEVEL_TOP), c(tok::BEVEL_BOTTOM), 7);
    let ink = if muted { Color32::from_rgb(0xf2, 0xa1, 0xa1) } else { TEXT };
    text_centred(ui, rect.center().x, rect.center().y, label, size, c(ink), a);
    resp
}

fn people_panel(ui: &mut Ui, body: Rect, conf: &mut Conference, call: &mut ActiveCall, audio: &SharedAudio) {
    let list = conf.participants.clone();
    let area = Rect::from_min_max(pos2(body.left() + 4.0, body.top() + 8.0), pos2(body.right() - 4.0, body.bottom() - 8.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Min)));
    child.set_clip_rect(area);
    kit::pa_scroll(&mut child, "pa-conf-parts", area.height(), [false, false], 0.0, false, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        for p in &list {
            person_row(ui, p, conf, call, audio);
        }
    });
}

/// The icons of a People row (`.i`: the emoji font with 0.15 em of letter spacing).
fn person_icons(p: &Participant) -> String {
    format!("{} {}", if p.mic_muted { "\u{1F507}" } else { "\u{ff399}" }, if p.camera { "\u{1F4F7}" } else { "\u{1F6AB}" })
}

fn person_row(ui: &mut Ui, p: &Participant, conf: &mut Conference, call: &mut ActiveCall, audio: &SharedAudio) {
    let h = if p.is_local { 40.0 } else { 87.0 };
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let pt = ui.painter();
    pt.rect_filled(Rect::from_min_max(pos2(row.left(), row.bottom() - 1.0), row.max), 0, HAIR);
    let left = row.left() + 10.0;
    let right = row.right() - 10.0;
    let line_cy = row.top() + 8.0 + if p.is_local { 11.5 } else { 14.0 };
    look::text(ui, left, line_cy, &p.name, 19.0, TEXT);
    // `.i`: three advances (an emoji, a space, an emoji) each followed by 0.15 em.
    let adv = emoji::ADVANCE_EM * 19.0;
    let ls = 0.15 * 19.0;
    let icons_w = 80.6;
    let mut ix = if p.is_local { right - icons_w } else { right - 75.0 - 10.0 - icons_w };
    let icons = person_icons(p);
    for ch in icons.chars() {
        if ch != ' ' {
            look::text_dim(ui, ix, line_cy, &ch.to_string(), 19.0, TEXT, 0.85);
        }
        ix += adv + ls;
    }
    if p.is_local {
        return;
    }
    let mb = Rect::from_min_size(pos2(right - 75.0, row.top() + 8.0), vec2(75.0, 28.0));
    let r = small_button(ui, mb, Id::new(("pa-conf-muteall", &p.identity)), "Mute for all", 16.0, !p.mic_muted, false);
    if r.tip("Turn their microphone off for everyone (they can unmute themselves)").clicked()
        && !p.mic_muted
        && let Some(c) = call.0.as_mut()
    {
        c.request_mute(&p.identity);
    }
    let vy = row.top() + 8.0 + 28.0 + 10.0;
    let (g, tip) = if p.muted_locally { ("\u{1F507}", "Unmute for me") } else { ("\u{1F50A}", "Mute for me") };
    let vb = Rect::from_min_size(pos2(left, vy), vec2(41.0, 32.0));
    if small_button(ui, vb, Id::new(("pa-conf-mute", &p.identity)), g, 17.0, true, p.muted_locally).tip(tip).clicked()
        && let Some(c) = call.0.as_mut()
    {
        c.set_muted(&p.identity, !p.muted_locally);
    }
    let slider = Rect::from_min_size(pos2(left + 41.0 + 10.0, vy + 8.0), vec2(right - left - 41.0 - 52.0 - 20.0, 16.0));
    let mut v = p.volume;
    let resp = look::range(ui, Pen::default(), slider, ("pa-conf-vol", &p.identity), &mut v);
    let pct = format!("{}%", (v * 100.0).round() as i32);
    look::text_right(ui, right, vy + 16.0, &pct, 16.0, tok::MUTED);
    if resp.changed()
        && let Some(c) = call.0.as_mut()
    {
        c.set_volume(&p.identity, v);
        remember_volume(audio, &p.name, &p.identity, v);
        if let Some(q) = conf.participants.iter_mut().find(|q| q.identity == p.identity) {
            q.volume = v;
        }
    }
}

// ---- the bar and its popovers ---------------------------------------------------------------------

/// Draws the bar and returns the box the popovers hang off.
#[allow(clippy::too_many_arguments)]
fn control_bar(
    ui: &mut Ui,
    bar_box: Rect,
    main: Rect,
    conf: &mut Conference,
    call: &mut ActiveCall,
    kind: CallKind,
    theater: bool,
    acts: &mut Vec<Act>,
) -> Rect {
    let n = 10 - usize::from(theater) + usize::from(kind == CallKind::Area);
    let row_w = n as f32 * 98.0 + (n as f32 - 1.0) * 8.0;
    let rect = if theater {
        // Floating over the picture: a bordered panel, 1 rem above the bottom, centred on what the
        // side panel leaves.
        let w = row_w + 24.0 + 4.0;
        let b = Rect::from_min_size(pos2((main.center().x - w / 2.0).round(), main.bottom() - 20.0 - 98.0), vec2(w, 98.0));
        pop_panel(ui, b);
        b
    } else {
        ui.painter().rect_filled(bar_box, 0, tok::SURFACE);
        ui.painter().rect_filled(Rect::from_min_size(bar_box.min, vec2(bar_box.width(), 2.0)), 0, tok::BORDER);
        ui.painter().rect_filled(Rect::from_min_size(bar_box.min + vec2(0.0, 2.0), vec2(bar_box.width(), 1.0)), 0, HAIR);
        bar_box
    };
    let top = rect.top() + 2.0 + 12.0;
    let mut x = (rect.center().x - row_w / 2.0).round();
    let mut next = |ui: &mut Ui, icon: &str, glyph: bool, label: &str, look: Look, dim: bool, id: &str| {
        let r = Rect::from_min_size(pos2(x, top), vec2(98.0, 70.0));
        x += 106.0;
        (bar_button(ui, r, icon, glyph, label, look, dim, id), r)
    };
    let s = conf.state.clone();
    let lit = |on: bool| if on { Look::On } else { Look::Plain };
    if next(ui, if s.mic_on { "\u{ff399}" } else { "\u{1F507}" }, false, "Mic", Look::Plain, !s.mic_on, "mic").0.clicked()
        && let Some(c) = call.0.as_mut()
    {
        c.set_mic(!s.mic_on);
    }
    if next(ui, if s.cam_on { "\u{1F4F7}" } else { "\u{1F6AB}" }, false, "Cam", Look::Plain, !s.cam_on, "cam").0.clicked()
        && let Some(c) = call.0.as_mut()
    {
        c.set_camera(!s.cam_on);
    }
    if next(ui, "\u{ff5a5}", false, if s.screen_on { "Stop" } else { "Share" }, lit(s.screen_on), false, "screen").0.clicked()
        && let Some(c) = call.0.as_mut()
    {
        c.set_screen(!s.screen_on);
    }
    let toggle = |conf: &mut Conference, which: Popover| {
        conf.ui.popover = if conf.ui.popover == Some(which) { None } else { Some(which) };
    };
    if next(ui, "\u{1F603}", false, "React", lit(conf.ui.popover == Some(Popover::React)), false, "react").0.clicked() {
        toggle(conf, Popover::React);
    }
    let filter_lit = conf.ui.popover == Some(Popover::Filter) || (conf.ui.popover.is_none() && conf.ui.filter != "none");
    if next(ui, "\u{ff32b}", false, "Filter", lit(filter_lit), false, "filter").0.clicked() {
        toggle(conf, Popover::Filter);
    }
    if next(ui, "\u{1F4AC}", false, "Chat", Look::Plain, false, "chat").0.clicked() {
        toggle_side(conf, Side::Chat);
    }
    if next(ui, "\u{1F465}", false, "People", Look::Plain, false, "people").0.clicked() {
        toggle_side(conf, Side::People);
    }
    if next(ui, "\u{f2699}", false, "Devices", lit(conf.ui.popover == Some(Popover::Devices)), false, "dev").0.clicked() {
        toggle(conf, Popover::Devices);
    }
    if !theater && next(ui, "\u{26F6}", true, "Full", lit(conf.ui.fullscreen), false, "full").0.clicked() {
        acts.push(Act::Fullscreen);
    }
    if kind == CallKind::Area && next(ui, "\u{1F5D5}", true, "Minimize", Look::Plain, false, "min").0.clicked() {
        acts.push(Act::Minimize);
    }
    if next(ui, "\u{1F6AA}", false, "Leave", Look::Leave, false, "leave").0.clicked() {
        acts.push(Act::Leave);
    }
    rect
}

fn toggle_side(conf: &mut Conference, tab: Side) {
    if conf.ui.side_open && conf.ui.side == tab {
        conf.ui.side_open = false;
    } else {
        conf.ui.side_open = true;
        conf.ui.side = tab;
        if tab == Side::Chat {
            conf.ui.focus_chat = true;
        }
    }
}

fn toast(ui: &mut Ui, main: Rect, text: &str, theater: bool) {
    let w = look::width(ui, text, 19.0);
    let size = vec2((w + 2.0 * (0.8 * REM + 2.0)).min(main.width() * 0.8), 19.0 + 2.0 * (0.5 * REM) + 4.0);
    let top = if theater { 0.8 * REM } else { 3.4 * REM };
    let r = Rect::from_center_size(pos2(main.center().x, top + size.y / 2.0), size);
    pop_panel(ui, r);
    text_centred(ui, r.center().x, r.center().y, text, 19.0, TEXT, 1.0);
}

/// The popover that is open, hanging off the bar.
fn popovers(ui: &mut Ui, bar: Rect, conf: &mut Conference, call: &mut ActiveCall, theater: bool) {
    let Some(which) = conf.ui.popover else { return };
    if which == Popover::Filter && conf.ui.previews.is_empty() {
        build_previews(ui.ctx(), &mut conf.ui.previews);
    }
    let bottom = if theater { bar.top() - 10.0 } else { bar.bottom() - 4.2 * REM };
    let title_font = font(14.4);
    let title = |ui: &Ui, x: f32, y: f32, s: &str| {
        kit::paint_spaced(ui.painter(), x, y + 7.5, s, &title_font, tok::DIM, 1.0);
    };
    match which {
        Popover::React => {
            let (w, h) = (362.0 + 32.0, 123.0);
            let rect = snap(Rect::from_min_size(pos2(bar.center().x - w / 2.0, bottom - h), vec2(w, h)));
            pop_panel(ui, rect);
            title(ui, rect.left() + 16.0, rect.top() + 16.0, "Reaction");
            for (i, (id, emoji, label)) in REACTIONS.into_iter().enumerate() {
                let b = Rect::from_min_size(pos2(rect.left() + 16.0 + i as f32 * 74.0, rect.top() + 16.0 + 15.0 + 10.0), vec2(66.0, 66.0));
                let resp = ui.interact(b, Id::new(("pa-conf-react", id)), Sense::click());
                let lift = if resp.hovered() { -2.0 } else { 0.0 };
                let b = b.translate(vec2(0.0, lift));
                let fill = if resp.hovered() { tok::SEGMENT_ON } else { tok::INSET };
                ui.painter().rect(b, CornerRadius::same(9), fill, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
                kit::paint_bevel(ui, b, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 9);
                text_centred(ui, b.center().x, b.center().y, emoji, 37.0, TEXT, 1.0);
                if resp.tip(label).clicked() {
                    if let Some(x) = call.0.as_mut() {
                        x.send_reaction(id);
                    }
                    conf.ui.popover = None;
                }
            }
        }
        Popover::Filter => {
            let (w, h) = (456.0 + 32.0, 327.0);
            let rect = snap(Rect::from_min_size(pos2(bar.center().x - w / 2.0, bottom - h), vec2(w, h)));
            pop_panel(ui, rect);
            title(ui, rect.left() + 16.0, rect.top() + 16.0, "Camera background");
            let grid_top = rect.top() + 16.0 + 15.0 + 10.0;
            for (i, (id, label, icon)) in FILTERS.into_iter().enumerate() {
                let (col, row) = (i % 4, i / 4);
                let b = Rect::from_min_size(pos2(rect.left() + 16.0 + col as f32 * 116.0, grid_top + row as f32 * 108.0), vec2(108.0, 100.0));
                let on = conf.ui.filter == id;
                let resp = ui.interact(b, Id::new(("pa-conf-filter", id)), Sense::click());
                let (fill, top, bottom_c, ink) = if on {
                    (tok::PRIMARY, tok::PRIMARY_TOP, tok::PRIMARY_BOTTOM, Color32::WHITE)
                } else {
                    (if resp.hovered() { tok::SEGMENT_ON } else { tok::INSET }, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, TEXT)
                };
                ui.painter().rect(b, CornerRadius::same(9), fill, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
                kit::paint_bevel(ui, b, top, bottom_c, 9);
                // The preview: 94 x 48 with its own 2 px border, 0.3 rem corners.
                let prev = Rect::from_min_size(pos2(b.left() + 7.0, b.top() + 16.5), vec2(94.0, 48.0));
                let prev = Rect::from_min_size(pos2(prev.left(), prev.top().round()), prev.size());
                ui.painter().rect_filled(prev, CornerRadius::same(6), tok::BORDER);
                let inner = prev.shrink(2.0);
                ui.painter().rect_filled(inner, CornerRadius::same(4), tok::DEEP_INSET);
                if let Some((h, uv)) = conf.ui.previews.get(id) {
                    ui.painter().image(h.id(), inner, *uv, Color32::WHITE);
                    let c = tok::BORDER;
                    ui.painter().rect_stroke(prev, CornerRadius::same(6), Stroke::new(2.0, c), StrokeKind::Inside);
                } else {
                    text_centred(ui, prev.center().x, prev.center().y, icon, 25.0, ink, 1.0);
                }
                let cap = if id == "bg-custom" { "Pick\u{2026}" } else { label };
                text_centred(ui, b.center().x, b.top() + 69.5 + 7.0, cap, 14.0, ink, 1.0);
                if resp.tip(label).clicked() {
                    conf.ui.filter = id;
                    conf.ui.popover = None;
                }
            }
            let wide = Rect::from_min_size(pos2(rect.left() + 16.0, grid_top + 208.0 + 10.0), vec2(456.0, 42.0));
            let resp = ui.interact(wide, Id::new("pa-conf-pickimg"), Sense::click());
            ui.painter().rect(wide, CornerRadius::same(8), if resp.hovered() { tok::HOVER } else { tok::INSET }, Stroke::new(tok::BORDER_W, tok::BORDER), StrokeKind::Inside);
            kit::paint_bevel(ui, wide, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 8);
            text_centred(ui, wide.center().x + 0.5, wide.center().y + 1.0, "\u{ff5bc} Choose an image\u{2026}", 17.0, TEXT, 1.0);
        }
        Popover::Devices => {
            let rows = device_list(conf);
            let w = 320.0;
            let n = rows.len().max(1) as f32;
            let h = 32.0 + n * 40.0 + (n - 1.0) * 10.0;
            let rect = snap(Rect::from_min_size(pos2(bar.center().x - w / 2.0, bottom - h), vec2(w, h)));
            pop_panel(ui, rect);
            if rows.is_empty() {
                look::text(ui, rect.left() + 16.0, rect.top() + 16.0 + 10.0, "No selectable devices.", 20.0, tok::MUTED);
                return;
            }
            // What is picked here is remembered (`remember_devices`), like a pick in the popup.
            let mut picked = Vec::new();
            for (i, (icon_label, list, active, which)) in rows.into_iter().enumerate() {
                let y = rect.top() + 16.0 + i as f32 * 50.0;
                let x = rect.left() + 16.0;
                // The label's text sits on the select's baseline, 2 px under the middle of the row.
                let lw = kit::paint_spaced(ui.painter(), x, y + 22.0, icon_label, &title_font, tok::DIM, 1.0);
                let shown = list.iter().find(|d| Some(&d.id) == active.as_ref()).map(|d| d.label.clone()).unwrap_or_default();
                let widest = list.iter().map(|d| look::width(ui, &d.label, 18.0)).fold(0.0, f32::max);
                let sel = Rect::from_min_size(pos2(x + lw, y), vec2(widest + SELECT_EXTRA, 40.0));
                let options: Vec<(String, String)> = list.iter().map(|d| (d.id.clone(), d.label.clone())).collect();
                if let Some(id) = look::select(ui, Pen::default(), sel, ("pa-conf-dev", which), &shown, 18.0, SELECT_TEXT_X, &options, true)
                    && let Some(c) = call.0.as_mut()
                {
                    if let Some(dev) = list.iter().find(|d| d.id == id) {
                        picked.push((which, dev.clone()));
                    }
                    match which {
                        0 => c.switch_camera(&id),
                        1 => c.switch_mic(&id),
                        _ => c.switch_speaker(&id),
                    }
                }
            }
            conf.ui.picked.extend(picked);
        }
    }
}

/// A `<select>` is its widest option plus the padding, the border and the arrow.
const SELECT_EXTRA: f32 = 42.0;
/// The text of a `<select>` starts this far inside its box (border, padding, the control's own 4 px).
const SELECT_TEXT_X: f32 = 14.0;

type DeviceRow<'a> = (&'a str, &'a Vec<Device>, &'a Option<String>, u8);

/// The picker rows: only kinds with two or more devices (CONFERENCE-81, 85).
fn device_list(conf: &Conference) -> Vec<DeviceRow<'_>> {
    let d = &conf.devices;
    [
        ("\u{1F4F7} Camera", &d.cameras, &d.cam_id, 0u8),
        ("\u{1F399} Microphone", &d.mics, &d.mic_id, 1),
        ("\u{1F50A} Speaker", &d.speakers, &d.speaker_id, 2),
    ]
    .into_iter()
    .filter(|r| r.1.len() >= 2)
    .collect()
}

/// The pictures on the filter cards: each generated background cover-fitted to the preview, and
/// the blur cards show the office scene blurred by `radius / 6` px (`buildFilters`). Built once when
/// the picker first opens; a browser build shows the icons instead.
#[cfg(not(target_arch = "wasm32"))]
fn build_previews(ctx: &egui::Context, out: &mut std::collections::HashMap<&'static str, (egui::TextureHandle, Rect)>) {
    use crate::lk::filter::{BgFilter, canvas};
    let (w, h) = (640, 360);
    let scene = canvas::paint_office(w, h);
    let mut put = |id: &'static str, img: egui::ColorImage, uv: Rect| {
        out.insert(id, (ctx.load_texture(format!("pa-conf/filter/{id}"), img, egui::TextureOptions::LINEAR), uv));
    };
    let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    for (id, f) in [("bg-blue", BgFilter::Blue), ("bg-office", BgFilter::Office), ("bg-space", BgFilter::Space)] {
        let img = match f {
            BgFilter::Blue => canvas::paint_blue(w, h),
            BgFilter::Office => scene.clone(),
            _ => canvas::paint_space(w, h),
        };
        put(id, cover(&img, 90, 44, 0.0), full);
    }
    for (id, radius) in [("blur", 10.0), ("blur-strong", 25.0)] {
        // The blurred layer is 110 x 64 and the card shows its middle 90 x 44.
        let img = cover(&scene, 110, 64, radius / 6.0);
        let uv = Rect::from_min_max(pos2(10.0 / 110.0, 10.0 / 64.0), pos2(100.0 / 110.0, 54.0 / 64.0));
        put(id, img, uv);
    }
}

#[cfg(target_arch = "wasm32")]
fn build_previews(_: &egui::Context, _: &mut std::collections::HashMap<&'static str, (egui::TextureHandle, Rect)>) {}

/// `background: center/cover` of `src` into `tw` x `th` (area-averaged), then a gaussian of `sigma` px.
#[cfg(not(target_arch = "wasm32"))]
fn cover(src: &crate::lk::media::RgbaImage, tw: usize, th: usize, sigma: f32) -> egui::ColorImage {
    let (sw, sh) = (src.width as f32, src.height as f32);
    let scale = (tw as f32 / sw).max(th as f32 / sh);
    let (vw, vh) = (tw as f32 / scale, th as f32 / scale);
    let (x0, y0) = ((sw - vw) / 2.0, (sh - vh) / 2.0);
    let mut px = vec![[0.0f32; 3]; tw * th];
    for y in 0..th {
        for x in 0..tw {
            let (ax, bx) = (x0 + x as f32 / scale, x0 + (x + 1) as f32 / scale);
            let (ay, by) = (y0 + y as f32 / scale, y0 + (y + 1) as f32 / scale);
            let (mut acc, mut n) = ([0.0f32; 3], 0.0f32);
            for sy in (ay.floor() as i32)..(by.ceil() as i32) {
                for sx in (ax.floor() as i32)..(bx.ceil() as i32) {
                    let wx = (bx.min(sx as f32 + 1.0) - ax.max(sx as f32)).max(0.0);
                    let wy = (by.min(sy as f32 + 1.0) - ay.max(sy as f32)).max(0.0);
                    let wgt = wx * wy;
                    let p = src.get((sx.max(0) as u32).min(src.width - 1), (sy.max(0) as u32).min(src.height - 1));
                    for c in 0..3 {
                        acc[c] += f32::from(p[c]) * wgt;
                    }
                    n += wgt;
                }
            }
            if n > 0.0 {
                px[y * tw + x] = [acc[0] / n, acc[1] / n, acc[2] / n];
            }
        }
    }
    if sigma > 0.1 {
        let radius = (sigma * 3.0).ceil() as i32;
        let kernel: Vec<f32> = (-radius..=radius).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
        let total: f32 = kernel.iter().sum();
        for horizontal in [true, false] {
            let mut next = px.clone();
            for y in 0..th as i32 {
                for x in 0..tw as i32 {
                    let mut acc = [0.0f32; 3];
                    for (k, wgt) in kernel.iter().enumerate() {
                        let d = k as i32 - radius;
                        let (sx, sy) = if horizontal { ((x + d).clamp(0, tw as i32 - 1), y) } else { (x, (y + d).clamp(0, th as i32 - 1)) };
                        let p = px[sy as usize * tw + sx as usize];
                        for c in 0..3 {
                            acc[c] += p[c] * wgt;
                        }
                    }
                    next[y as usize * tw + x as usize] = [acc[0] / total, acc[1] / total, acc[2] / total];
                }
            }
            px = next;
        }
    }
    let pixels = px.iter().map(|p| Color32::from_rgb(p[0].round() as u8, p[1].round() as u8, p[2].round() as u8)).collect();
    egui::ColorImage { size: [tw, th], source_size: egui::Vec2::new(tw as f32, th as f32), pixels }
}
