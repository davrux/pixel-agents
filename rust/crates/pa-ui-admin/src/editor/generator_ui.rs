//! The avatar generator overlay ("✨ Create Character", EDITORS-48, EDITORS-75): MetroCity parts,
//! an animated preview, `Save as my avatar` and `Edit pixels`. Non-modal; its selection, facing and
//! track persist between opens. Panel id `"avatar-creator"`.

use bevy::prelude::*;
use bevy::tasks::Task;
use bevy_egui::EguiContexts;
use pa_client_core::Panels;
use pa_client_core::egui::{self, Color32, Pos2, CornerRadius, Rect, Sense, Stroke, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::Viewer;
use pa_client_core::server_io::ServerAccess;

use super::gallery::AVATAR_PREFIX;
use super::generator::{
    FacingOrLeft, Generator, HAIR_COUNT, OUTFIT_COUNT, PartSelection, PartSheets, SKIN_COUNT, TRACKS,
};
use super::gfx::{Textures, paint_frame};
use super::view::sheet_request;
use super::{Category, EditRequest, EditorTarget};
use crate::http::{self, Reply};

const PICKED: Color32 = Color32::from_rgb(0xe2, 0x58, 0x5a);

#[derive(Resource, Default)]
pub struct GeneratorUi {
    generator: Generator,
    last_tick: f64,
    saves: Vec<Task<Reply>>,
}

/// The dialog is `min(94vw, 52rem)` wide plus its 2 px border, and as tall as its content.
const DIALOG_W: f32 = 1044.0;
const DIALOG_H: f32 = 699.0;
const SW: f32 = 74.0;
const NONE_W: f32 = 62.0;
const NONE_H: f32 = 78.0;

/// Pixel-exact fractions of the original's rem box model are kept in the numbers below
/// (`client/src/editor/CharacterCreator.ts`, boxes read off the reference's `generator.boxes.txt`).
const SPARKLE_SIZE: f32 = 25.0;
const SPARKLE_DX: f32 = 0.0;
const SPARKLE_DY: f32 = 0.0;
const TITLE_TRACK: f32 = 0.31;

fn rect_at(o: Pos2, x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(o + Vec2::new(x, y), Vec2::new(w, h))
}

fn text_c(ui: &egui::Ui, rect: Rect, text: &str, size: f32, color: Color32) {
    let font = egui::FontId::proportional(size);
    let w = pa_client_core::emoji::text_width(ui.painter(), text, &font, color);
    pa_client_core::emoji::paint_text(ui.painter(), rect.center().x - w / 2.0, rect.center().y, text, &font, color);
}

/// `.cc-seg button`: transparent, or `#37342f` with a lighter top and darker bottom when on.
fn seg_button(ui: &mut egui::Ui, rect: Rect, label: &str, on: bool, drop: f32) -> egui::Response {
    let resp = ui.interact(rect, ui.id().with(("cc-seg", label)), Sense::click());
    if on {
        ui.painter().rect_filled(rect, CornerRadius::same(7), tok::SEGMENT_ON);
        kit::paint_bevel(
            ui,
            rect.expand(tok::BORDER_W),
            Color32::from_rgb(83, 80, 76),
            Color32::from_rgb(36, 34, 31),
            9,
        );
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(7), tok::HOVER);
    }
    text_c(ui, rect.translate(Vec2::new(0.0, drop)), label, 19.0, if on { Color32::WHITE } else { tok::MUTED });
    resp
}

/// `.cc-sw`: a 74 px tile, the 64 px picture sitting on the bottom edge. `none` is the 62 px
/// "no part" tile with the dim glyph.
fn swatch(
    ui: &mut egui::Ui,
    tex: &Textures,
    sheets: &PartSheets,
    rect: Rect,
    sel: Option<PartSelection>,
    on: bool,
) -> egui::Response {
    let resp = ui.interact(rect, ui.id().with(("cc-sw", rect.min.x as i32, rect.min.y as i32)), Sense::click());
    let radius = CornerRadius::same(7);
    ui.painter().rect_filled(rect, radius, tok::DEEP_INSET);
    match sel {
        Some(s) => paint_frame(
            ui,
            tex,
            &Generator::thumbnail(sheets, s),
            Rect::from_min_size(Pos2::new(rect.left() + 5.0, rect.bottom() - 5.0 - 64.0), Vec2::splat(64.0)),
            Color32::WHITE,
        ),
        None => text_c(ui, rect.translate(Vec2::new(1.0, 0.0)), "\u{2205}", 16.0, tok::DIM),
    }
    if resp.hovered() {
        ui.painter().rect_filled(rect, radius, kit::HOVER_WASH);
    }
    if on {
        ui.painter().rect_stroke(rect, radius, Stroke::new(2.0, PICKED), egui::StrokeKind::Inside);
        ui.painter().rect_stroke(rect.shrink(2.0), CornerRadius::same(5), Stroke::new(2.0, PICKED), egui::StrokeKind::Inside);
    } else {
        ui.painter().rect_stroke(rect, radius, Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
        kit::paint_bevel(ui, rect, tok::BEVEL_TOP, tok::BEVEL_BOTTOM, 7);
    }
    resp
}

/// `.cc-b`: 19 px on the inset surface, .4 rem corners.
fn cc_button(ui: &mut egui::Ui, rect: Rect, label: &str, tone: Tone) -> egui::Response {
    let look = kit::Look { size: 19.0, radius: 8, ..kit::Look::SMALL };
    // Emoji buttons: the original's label sits a pixel lower (measured on both footer buttons).
    let dy = if label.is_ascii() { 0.0 } else { 1.0 };
    kit::button_at_look_dy(ui, rect, label, look, tone, dy)
}

/// `saveSheetQuietly('/art/avatar', composed)`.
fn save(access: &ServerAccess, c: &super::generator::Composed) -> Option<Task<Reply>> {
    let png = c.sheet_png().ok()?;
    let header = c.sheet_header();
    Some(http::spawn(access, sheet_request("/art/avatar".into(), png, &header)))
}

pub fn generator_panel(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    mut st: ResMut<GeneratorUi>,
    mut target: ResMut<EditorTarget>,
    viewer: Option<Res<Viewer>>,
    access: Option<Res<ServerAccess>>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let st = &mut *st;
    st.saves.retain_mut(|t| match http::poll(t) {
        Some(r) => {
            if !r.ok() {
                warn!("[assets] saving /art/avatar failed: {}", r.reason());
            }
            false
        }
        None => true,
    });
    if !panels.is_open("avatar-creator") {
        return Ok(());
    }
    let Some(access) = access else { return Ok(()) };
    let now = ctx.input(|i| i.time);
    if now - st.last_tick > 0.15 {
        st.generator.anim += 1;
        st.last_tick = now;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(150));
    let mut close = false;
    let mut edit = false;
    let mut do_save = false;
    let Some(sheets) = PartSheets::bundled() else { return Ok(()) };
    let tex = Textures::of(&ctx);
    let screen = ctx.content_rect();
    let pos = screen.center() - Vec2::new(DIALOG_W, DIALOG_H) / 2.0;
    egui::Area::new(egui::Id::new("pa-cc"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(&ctx, |ui| {
            let r = kit::panel_frame().show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let (inner, _) = ui.allocate_exact_size(Vec2::new(DIALOG_W - 4.0, DIALOG_H - 4.0), Sense::hover());
                let o = inner.min - Vec2::splat(2.0);
                let g = &mut st.generator;
                // Head: h4 at 1.25 rem, a 1 px lighter line over the 2 px rule, the 38 px close chip.
                {
                    let p = ui.painter();
                    p.hline(
                        (o.x + 2.0)..=(o.x + DIALOG_W - 2.0),
                        o.y + 63.5,
                        Stroke::new(1.0, Color32::from_rgb(0x2c, 0x2a, 0x28)),
                    );
                    p.rect_filled(rect_at(o, 2.0, 64.0, DIALOG_W - 4.0, 2.0), 0, tok::BORDER);
                    // The sparkles are smaller and a little lower in the original, and the bold
                    // title carries the h4 tracking (`kit::HEAD_TRACK`).
                    let font = egui::FontId::proportional(25.0);
                    let lead = pa_client_core::emoji::text_width(p, "\u{2728} ", &font, tok::TEXT_BRIGHT);
                    pa_client_core::emoji::paint_text(
                        p,
                        o.x + 19.0 + SPARKLE_DX,
                        o.y + 34.0 + SPARKLE_DY,
                        "\u{2728}",
                        &egui::FontId::proportional(SPARKLE_SIZE),
                        tok::TEXT_BRIGHT,
                    );
                    kit::paint_bold_tracked(
                        p,
                        o.x + 19.0 + lead,
                        o.y + 34.0,
                        "Create Character",
                        &font,
                        tok::TEXT_BRIGHT,
                        TITLE_TRACK,
                    );
                }
                let mut xui = ui.new_child(egui::UiBuilder::new().max_rect(rect_at(o, 987.0, 14.0, 38.0, 38.0)));
                if kit::panel_close_button(&mut xui).clicked() {
                    close = true;
                }
                // Preview column.
                let frames = g.current_frames(sheets);
                let f = &frames[g.anim % frames.len().max(1)];
                let stage = rect_at(o, 125.5, 84.0, 244.0, 244.0);
                {
                    let p = ui.painter();
                    p.rect_filled(stage, CornerRadius::same(9), tok::DEEP_INSET);
                    p.rect_stroke(stage, CornerRadius::same(9), Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
                }
                kit::paint_bevel(ui, stage, tok::PANEL_BEVEL_TOP, tok::PANEL_BEVEL_BOTTOM, 9);
                let cv = Pos2::new((stage.min.x + 10.0).floor(), (stage.min.y + 10.0).floor());
                paint_frame(ui, &tex, f, Rect::from_min_size(cv, Vec2::splat(224.0)), Color32::WHITE);
                // Direction strip (centred), pose tabs (the widest, which sets the column's width).
                let facings = [FacingOrLeft::Down, FacingOrLeft::Right, FacingOrLeft::Up, FacingOrLeft::Left];
                // The original's measured button widths (its face has other advances than ours).
                let dw = [29.1_f32, 31.5, 29.1, 31.5];
                let dtotal = dw.iter().sum::<f32>() + 6.0 * 3.0 + 10.0 + 4.0;
                let seg = |ui: &egui::Ui, rect: Rect| {
                    ui.painter().rect_filled(rect, CornerRadius::same(10), tok::DEEP_INSET);
                    ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
                };
                let tw = [71.3_f32, 70.1, 90.4, 93.8, 91.4];
                let ttotal = tw.iter().sum::<f32>() + 6.0 * 4.0 + 10.0 + 4.0;
                let col_w = ttotal;
                let dseg = rect_at(o, 20.0 + (col_w - dtotal) / 2.0, 338.0, dtotal, 47.0);
                seg(ui, dseg);
                let mut x = dseg.left() + 7.0;
                for (i, fc) in facings.iter().enumerate() {
                    let r = Rect::from_min_size(Pos2::new(x, dseg.top() + 7.0), Vec2::new(dw[i], 33.0));
                    if seg_button(ui, r, fc.arrow(), g.facing == *fc, 0.0).clicked() {
                        g.set_facing(*fc);
                    }
                    x += dw[i] + 6.0;
                }
                let tseg = rect_at(o, 20.0, 395.0, col_w, 51.0);
                seg(ui, tseg);
                let mut x = tseg.left() + 7.0;
                for (i, (name, label, _, _)) in TRACKS.iter().enumerate() {
                    let r = Rect::from_min_size(Pos2::new(x, tseg.top() + 7.0), Vec2::new(tw[i], 37.0));
                    // The ⌨ glyph makes the original's Typing line box a pixel taller, so its label sits one lower.
                    if seg_button(ui, r, label, g.track == *name, if *name == "typing" { 2.0 } else { 1.0 }).clicked() {
                        g.set_track(name);
                    }
                    x += tw[i] + 6.0;
                }
                // Controls column: three labelled groups of 74 px tiles, 8 px apart, wrapping at 531 px.
                let cx = 493.0;
                let cw = 531.0;
                let mut y = 92.0;
                for group in 0..3 {
                    let (name, count, has_none) = match group {
                        0 => ("SKIN", SKIN_COUNT as i32, false),
                        1 => ("HAIR", HAIR_COUNT as i32, true),
                        _ => ("OUTFIT", OUTFIT_COUNT as i32, true),
                    };
                    kit::paint_spaced(
                        ui.painter(),
                        o.x + 496.0,
                        o.y + y + 7.5,
                        name,
                        &egui::FontId::proportional(14.4),
                        tok::DIM,
                        1.0,
                    );
                    y += 27.0;
                    // Tile list: the index each selects and its width.
                    let mut tiles: Vec<(i32, f32)> = Vec::new();
                    if has_none {
                        tiles.push((-1, NONE_W));
                    }
                    tiles.extend((0..count).map(|i| (i, SW)));
                    // Wrap into lines; a line is as tall as its tallest tile and the others stretch.
                    let mut lines: Vec<Vec<(i32, f32)>> = vec![Vec::new()];
                    let mut used = 0.0;
                    for t in tiles {
                        let need = if lines.last().unwrap().is_empty() { t.1 } else { used + 8.0 + t.1 };
                        if need > cw && !lines.last().unwrap().is_empty() {
                            lines.push(Vec::new());
                            used = t.1;
                        } else {
                            used = need;
                        }
                        lines.last_mut().unwrap().push(t);
                    }
                    for line in &lines {
                        let h = if line.iter().any(|t| t.0 == -1) { NONE_H } else { SW };
                        let mut x = cx;
                        for &(i, w) in line {
                            let rect = rect_at(o, x, y, w, h);
                            let sel = (i >= 0).then_some(match group {
                                0 => PartSelection { skin: i, hair: -1, outfit: -1 },
                                1 => PartSelection { skin: g.sel.skin, hair: i, outfit: -1 },
                                _ => PartSelection { skin: g.sel.skin, hair: -1, outfit: i },
                            });
                            let on = match group {
                                0 => g.sel.skin == i,
                                1 => g.sel.hair == i,
                                _ => g.sel.outfit == i,
                            };
                            if swatch(ui, &tex, sheets, rect, sel, on).clicked() {
                                match group {
                                    0 => g.sel.skin = i,
                                    1 => g.sel.hair = i,
                                    _ => g.sel.outfit = i,
                                }
                            }
                            x += w + 8.0;
                        }
                        y += h + 8.0;
                    }
                    // The next label sits 18 px under the last line (8 gap + 8 margin + 2).
                    y += 10.0;
                }
                // Foot: a 2 px rule with a 1 px lighter line under it, the hint and the three buttons.
                {
                    let p = ui.painter();
                    p.rect_filled(rect_at(o, 2.0, 621.0, DIALOG_W - 4.0, 2.0), 0, tok::BORDER);
                    p.hline(
                        (o.x + 2.0)..=(o.x + DIALOG_W - 2.0),
                        o.y + 623.5,
                        Stroke::new(1.0, Color32::from_rgb(0x2c, 0x2a, 0x28)),
                    );
                    pa_client_core::emoji::paint_text(
                        p,
                        o.x + 20.0,
                        o.y + 660.0,
                        "Saves as your avatar. Your display name is set in Settings.",
                        &egui::FontId::proportional(16.0),
                        tok::DIM,
                    );
                }
                let labels = [("Cancel", Tone::Plain, 43.0), ("\u{270e} Edit pixels", Tone::Plain, 46.0), ("\u{2714} Save as my avatar", Tone::Primary, 46.0)];
                let mut right = o.x + 1024.0;
                for (i, (label, tone, h)) in labels.iter().enumerate().rev() {
                    let w = [78.0_f32, 116.5, 166.4][i];
                    let r = Rect::from_min_size(Pos2::new(right - w, o.y + 660.0 - h / 2.0), Vec2::new(w, *h));
                    let resp = cc_button(ui, r, label, *tone);
                    if resp.clicked() {
                        match i {
                            0 => close = true,
                            1 => edit = true,
                            _ => do_save = true,
                        }
                    }
                    if i == 1 {
                        resp.on_hover_text("Save, then fine-tune the frames (paint + copy/paste) in the editor");
                    }
                    right -= w + 12.0;
                }
            });
            kit::paint_bevel(ui, r.response.rect, tok::PANEL_BEVEL_TOP, tok::PANEL_BEVEL_BOTTOM, tok::PANEL_RADIUS);
        });
    if (do_save || edit)
        && let Some(sheets) = PartSheets::bundled()
    {
        let composed = st.generator.compose(sheets);
        if let Some(t) = save(&access, &composed) {
            st.saves.push(t);
        }
        if edit {
            let me = viewer
                .as_ref()
                .map(|v| format!("{AVATAR_PREFIX}{}", v.user_id))
                .unwrap_or_default();
            target.request = Some(EditRequest {
                category: Category::Avatar,
                id: Some(me),
                back_to: Some("avatar"),
                composed: Some(composed),
            });
            panels.open("editor");
        }
        close = true;
    }
    if close {
        panels.close("avatar-creator");
    }
    Ok(())
}
