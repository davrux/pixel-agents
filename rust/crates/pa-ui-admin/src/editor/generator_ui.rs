//! The avatar generator overlay ("✨ Create Character", EDITORS-48, EDITORS-75): MetroCity parts,
//! an animated preview, `Save as my avatar` and `Edit pixels`. Non-modal; its selection, facing and
//! track persist between opens. Panel id `"avatar-creator"`.

use bevy::prelude::*;
use bevy::tasks::Task;
use bevy_egui::EguiContexts;
use pa_client_core::Panels;
use pa_client_core::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::Viewer;
use pa_client_core::server_io::ServerAccess;

use super::gallery::AVATAR_PREFIX;
use super::generator::{
    FacingOrLeft, Generator, HAIR_COUNT, OUTFIT_COUNT, PartSelection, PartSheets, SKIN_COUNT, TRACKS,
};
use super::gfx::{Textures, checker, paint_frame};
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

fn swatch(
    ui: &mut egui::Ui,
    tex: &Textures,
    sheets: &PartSheets,
    sel: Option<PartSelection>,
    on: bool,
) -> egui::Response {
    let size = Vec2::splat(32.0 * 2.0);
    let (rect, resp) = ui.allocate_exact_size(size + Vec2::splat(4.0), Sense::click());
    ui.painter().rect_filled(rect, 4.0, tok::DEEP_INSET);
    match sel {
        Some(s) => paint_frame(
            ui,
            tex,
            &Generator::thumbnail(sheets, s),
            rect.shrink(2.0),
            Color32::WHITE,
        ),
        None => {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "⌀",
                egui::FontId::proportional(20.0),
                tok::MUTED,
            );
        }
    }
    let stroke = if on {
        Stroke::new(2.0, PICKED)
    } else {
        Stroke::new(tok::BORDER_W, tok::BORDER)
    };
    ui.painter().rect_stroke(rect, 4.0, stroke, egui::StrokeKind::Inside);
    resp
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
    let mut open = true;
    let mut close = false;
    let mut edit = false;
    let mut do_save = false;
    kit::panel(
        &ctx,
        "pa-cc",
        "✨ Create Character",
        &mut open,
        Pos2::new(200.0, 80.0),
        30.0 * tok::REM,
        |ui| {
            let Some(sheets) = PartSheets::bundled() else {
                ui.label("Could not load character parts.");
                return;
            };
            let tex = Textures::of(ui.ctx());
            let g = &mut st.generator;
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let frames = g.current_frames(sheets);
                    let f = &frames[g.anim % frames.len().max(1)];
                    let size = Vec2::splat(32.0 * 7.0);
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    checker(ui.painter(), rect, rect.min, 14.0);
                    paint_frame(ui, &tex, f, Rect::from_min_size(rect.min, size), Color32::WHITE);
                    ui.horizontal(|ui| {
                        for f in [
                            FacingOrLeft::Down,
                            FacingOrLeft::Right,
                            FacingOrLeft::Up,
                            FacingOrLeft::Left,
                        ] {
                            if kit::button(ui, f.arrow(), if g.facing == f { Tone::Primary } else { Tone::Plain })
                                .clicked()
                            {
                                g.set_facing(f);
                            }
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for (name, label, _, _) in TRACKS {
                            if kit::button(ui, label, if g.track == name { Tone::Primary } else { Tone::Plain })
                                .clicked()
                            {
                                g.set_track(name);
                            }
                        }
                    });
                });
                ui.vertical(|ui| {
                    kit::caption(ui, "Skin");
                    ui.horizontal_wrapped(|ui| {
                        for i in 0..SKIN_COUNT as i32 {
                            let s = PartSelection {
                                skin: i,
                                hair: -1,
                                outfit: -1,
                            };
                            if swatch(ui, &tex, sheets, Some(s), g.sel.skin == i).clicked() {
                                g.sel.skin = i;
                            }
                        }
                    });
                    kit::caption(ui, "Hair");
                    ui.horizontal_wrapped(|ui| {
                        if swatch(ui, &tex, sheets, None, g.sel.hair == -1).clicked() {
                            g.sel.hair = -1;
                        }
                        for i in 0..HAIR_COUNT as i32 {
                            let s = PartSelection {
                                skin: g.sel.skin,
                                hair: i,
                                outfit: -1,
                            };
                            if swatch(ui, &tex, sheets, Some(s), g.sel.hair == i).clicked() {
                                g.sel.hair = i;
                            }
                        }
                    });
                    kit::caption(ui, "Outfit");
                    ui.horizontal_wrapped(|ui| {
                        if swatch(ui, &tex, sheets, None, g.sel.outfit == -1).clicked() {
                            g.sel.outfit = -1;
                        }
                        for i in 0..OUTFIT_COUNT as i32 {
                            let s = PartSelection {
                                skin: g.sel.skin,
                                hair: -1,
                                outfit: i,
                            };
                            if swatch(ui, &tex, sheets, Some(s), g.sel.outfit == i).clicked() {
                                g.sel.outfit = i;
                            }
                        }
                    });
                });
            });
            ui.label(
                RichText::new("Saves as your avatar. Your display name is set in Settings.")
                    .size(12.0)
                    .color(tok::MUTED),
            );
            ui.horizontal(|ui| {
                if kit::button(ui, "Cancel", Tone::Plain).clicked() {
                    close = true;
                }
                if kit::button(ui, "✎ Edit pixels", Tone::Plain)
                    .on_hover_text("Save, then fine-tune the frames (paint + copy/paste) in the editor")
                    .clicked()
                {
                    edit = true;
                }
                if kit::button(ui, "✔ Save as my avatar", Tone::Primary).clicked() {
                    do_save = true;
                }
            });
        },
    );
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
    if !open || close {
        panels.close("avatar-creator");
    }
    Ok(())
}
