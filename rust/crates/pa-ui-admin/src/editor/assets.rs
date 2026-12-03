//! The Assets panel (admins; `OfficeScene.ts` §3.9: gallery skins and pets with Edit, Copy,
//! Delete/Reset and `＋ New avatar`) and the "Your avatar" block (EDITORS-49, 72, 73: preview,
//! `✨ Create`, `✏ Edit`, `Save as template`, "Start from a template").
//!
//! Panel ids: `"assets"` and `"avatar"`.

use bevy::prelude::*;
use bevy::tasks::Task;
use bevy_egui::EguiContexts;
use pa_client_core::Panels;
use pa_client_core::egui::{self, Pos2, RichText, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::{Outbox, Viewer};
use pa_client_core::server_io::ServerAccess;
use serde_json::json;

use super::gallery::{AVATAR_PREFIX, Gallery, next_char_id};
use super::gfx::{Textures, thumb_box};
use super::model::{encode_sheet, sheet_header, skin_label, spec_json};
use super::view::sheet_request;
use super::{Category, EditRequest, EditorTarget};
use crate::http::{self, Reply};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Avatars,
    Pets,
}

enum Pending {
    /// Delete (custom) or Reset (bundled, pets): `(assetType, id, label, is_delete)`.
    Remove(&'static str, String, String, bool),
    /// Save as template: the name prompt.
    TemplateName(String),
}

#[derive(Resource, Default)]
pub struct AssetsUi {
    tab: Tab,
    pending: Option<Pending>,
    copies: Vec<Task<Reply>>,
}

fn pet_label(id: &str, name: Option<&str>) -> String {
    match name.filter(|n| !n.is_empty()) {
        Some(n) => n.to_owned(),
        None => id.replacen('_', " ", 1),
    }
}

/// `saveSheetQuietly`: encode a template and POST it; a refusal is only logged.
fn save_quietly(access: &ServerAccess, path: String, gallery: &mut Gallery, id: &str) -> Option<Task<Reply>> {
    let t = gallery.template(access, id)?;
    let e = gallery.entry(id)?.clone();
    let mut spec = t.spec.clone().unwrap_or_else(crate::shared::default_character_spec);
    spec.frame_w = e.frame.0;
    spec.frame_h = e.frame.1;
    let header = sheet_header(t.name.as_deref().unwrap_or(""), Some(&spec_json(&spec)), None);
    let access = access.clone();
    Some(http::spawn_future(async move {
        let img = encode_sheet(&t.work, e.frame.0 as usize, e.frame.1 as usize);
        match crate::media::encode_png(&img) {
            Ok(png) => http::send(&access, sheet_request(path, png, &header)).await,
            Err(e) => Reply {
                status: 0,
                body: e.to_string().into_bytes(),
            },
        }
    }))
}

#[allow(clippy::too_many_arguments)]
pub fn assets_panel(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    mut st: ResMut<AssetsUi>,
    mut gallery: ResMut<Gallery>,
    mut target: ResMut<EditorTarget>,
    mut outbox: ResMut<Outbox>,
    viewer: Option<Res<Viewer>>,
    access: Option<Res<ServerAccess>>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let Some(access) = access else { return Ok(()) };
    let st = &mut *st;
    st.copies.retain_mut(|t| match http::poll(t) {
        Some(r) => {
            if !r.ok() {
                warn!("[assets] saving a copy failed: {}", r.reason());
            }
            false
        }
        None => true,
    });
    let is_admin = viewer.as_ref().is_some_and(|v| v.is_admin);
    if panels.is_open("assets") && is_admin {
        let mut open = true;
        kit::panel(
            &ctx,
            "pa-assets",
            "Assets",
            &mut open,
            Pos2::new(80.0, 80.0),
            22.0 * tok::REM,
            |ui| {
                kit::segmented(ui, &mut st.tab, &[(Tab::Avatars, "Avatars"), (Tab::Pets, "Pets")]);
                ui.add_space(4.0);
                let tex = Textures::of(ui.ctx());
                let rows: Vec<(String, String, bool)> = match st.tab {
                    Tab::Avatars => gallery
                        .gallery()
                        .map(|e| (e.id.clone(), e.id.clone(), !gallery.bundled.contains(&e.id)))
                        .collect(),
                    Tab::Pets => gallery
                        .pets
                        .iter()
                        .map(|e| (e.id.clone(), pet_label(&e.id, e.name.as_deref()), false))
                        .collect(),
                };
                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    if rows.is_empty() {
                        kit::caption(ui, "None yet.");
                    }
                    for (id, label, custom) in rows {
                        ui.horizontal(|ui| {
                            let thumb = gallery.thumbnail(&access, &id);
                            match thumb {
                                Some(f) => {
                                    let s = (40.0 / f.h.max(1) as f32).min(2.0);
                                    thumb_box(ui, &tex, &f, Vec2::new(f.w as f32 * s, f.h as f32 * s), None);
                                }
                                None => {
                                    ui.allocate_exact_size(Vec2::new(24.0, 40.0), egui::Sense::hover());
                                }
                            }
                            ui.label(&label);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let is_pet = st.tab == Tab::Pets;
                                let (word, tone) = if custom {
                                    ("Delete", Tone::Danger)
                                } else {
                                    ("Reset", Tone::Plain)
                                };
                                if kit::button(ui, word, tone).clicked() {
                                    let name = gallery
                                        .entry(&id)
                                        .and_then(|e| e.name.clone())
                                        .unwrap_or_else(|| label.clone());
                                    st.pending = Some(Pending::Remove(
                                        if is_pet { "pet" } else { "character" },
                                        id.clone(),
                                        name,
                                        custom,
                                    ));
                                }
                                if !is_pet && kit::button(ui, "Copy", Tone::Plain).clicked() && gallery.has_art(&id) {
                                    let new_id = next_char_id(&gallery);
                                    let path = format!("/art/asset/character/{}", http::enc(&new_id));
                                    if let Some(t) = save_quietly(&access, path, &mut gallery, &id) {
                                        st.copies.push(t);
                                    }
                                }
                                if kit::button(ui, "Edit", Tone::Plain).clicked() {
                                    target.request = Some(EditRequest {
                                        category: if is_pet { Category::Pet } else { Category::Character },
                                        id: Some(id.clone()),
                                        back_to: Some("assets"),
                                        composed: None,
                                    });
                                    panels.close("assets");
                                    panels.open("editor");
                                }
                            });
                        });
                    }
                });
                if st.tab == Tab::Avatars && kit::button_wide(ui, "＋ New avatar", Tone::Primary).clicked() {
                    target.request = Some(EditRequest {
                        category: Category::Character,
                        id: None,
                        back_to: Some("assets"),
                        composed: None,
                    });
                    panels.close("assets");
                    panels.open("editor");
                }
            },
        );
        if !open {
            panels.close("assets");
        }
    }
    if panels.is_open("avatar") {
        avatar_block(
            &ctx,
            st,
            &mut panels,
            &mut gallery,
            &mut target,
            &mut outbox,
            viewer.as_deref(),
            &access,
        );
    }
    // The confirmations and the name prompt.
    match st.pending.take() {
        Some(Pending::Remove(ty, id, name, del)) => {
            let word = if del { "Delete" } else { "Reset" };
            let msg = format!("{word} “{name}”?");
            match kit::dialog(
                &ctx,
                "pa-assets-remove",
                word,
                &msg,
                &[
                    (word, if del { Tone::Danger } else { Tone::Primary }),
                    ("Cancel", Tone::Plain),
                ],
            ) {
                Some(0) => outbox.send("deleteAsset", json!({ "assetType": ty, "name": id })),
                Some(_) => {}
                None => st.pending = Some(Pending::Remove(ty, id, name, del)),
            }
        }
        Some(Pending::TemplateName(mut name)) => {
            let mut done = None;
            egui::Window::new("Save as template")
                .id(egui::Id::new("pa-assets-tplname"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .frame(kit::panel_frame().inner_margin(egui::Margin::same(16)))
                .show(&ctx, |ui| {
                    ui.label("Name for the new template:");
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut name)
                            .char_limit(16)
                            .background_color(tok::DEEP_INSET),
                    );
                    ui.horizontal(|ui| {
                        if kit::button(ui, "Save", Tone::Primary).clicked()
                            || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            done = Some(true);
                        }
                        if kit::button(ui, "Cancel", Tone::Plain).clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            done = Some(false);
                        }
                    });
                });
            match done {
                Some(true) => outbox.send("avatarToTemplate", json!({ "name": name })),
                Some(false) => {}
                None => st.pending = Some(Pending::TemplateName(name)),
            }
        }
        None => {}
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn avatar_block(
    ctx: &egui::Context,
    st: &mut AssetsUi,
    panels: &mut Panels,
    gallery: &mut Gallery,
    target: &mut EditorTarget,
    outbox: &mut Outbox,
    viewer: Option<&Viewer>,
    access: &ServerAccess,
) {
    let me = viewer
        .map(|v| format!("{AVATAR_PREFIX}{}", v.user_id))
        .unwrap_or_default();
    let admin = viewer.is_some_and(|v| v.is_admin);
    let has_art = gallery.has_art(&me);
    let mut open = true;
    kit::panel(
        ctx,
        "pa-avatar",
        "Your avatar",
        &mut open,
        Pos2::new(120.0, 100.0),
        22.0 * tok::REM,
        |ui| {
            let tex = Textures::of(ui.ctx());
            ui.horizontal(|ui| {
                if let Some(f) = gallery.thumbnail(access, &me) {
                    let s = (4.0 * tok::REM) / f.h.max(1) as f32;
                    thumb_box(ui, &tex, &f, Vec2::new(f.w as f32 * s, f.h as f32 * s), None);
                }
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        if kit::button(ui, "✨ Create", Tone::Primary).clicked() {
                            panels.open("avatar-creator");
                        }
                        if ui
                            .add_enabled_ui(has_art, |ui| kit::button(ui, "✏ Edit", Tone::Plain))
                            .inner
                            .clicked()
                        {
                            target.request = Some(EditRequest {
                                category: Category::Avatar,
                                id: Some(me.clone()),
                                back_to: Some("avatar"),
                                composed: None,
                            });
                            panels.close("avatar");
                            panels.open("editor");
                        }
                        if admin
                            && ui
                                .add_enabled_ui(has_art, |ui| kit::button(ui, "Save as template", Tone::Plain))
                                .inner
                                .clicked()
                        {
                            let def = viewer
                                .map(|v| v.username.clone())
                                .filter(|n| !n.is_empty())
                                .unwrap_or_else(|| "My Avatar".into());
                            st.pending = Some(Pending::TemplateName(def.chars().take(16).collect()));
                        }
                    });
                    ui.label(
                        RichText::new(
                            "Your avatar is your own copy — editing or deleting a template never changes it.",
                        )
                        .size(12.0)
                        .color(tok::MUTED),
                    );
                });
            });
            ui.add_space(6.0);
            kit::caption(ui, "Start from a template");
            let others: Vec<(String, Option<String>)> =
                gallery.gallery().map(|e| (e.id.clone(), e.name.clone())).collect();
            ui.horizontal_wrapped(|ui| {
                for (id, name) in &others {
                    let Some(f) = gallery.thumbnail(access, id) else {
                        continue;
                    };
                    let s = 40.0 / f.h.max(1) as f32;
                    let r = thumb_box(ui, &tex, &f, Vec2::new(f.w as f32 * s, f.h as f32 * s), None)
                        .on_hover_text(skin_label(id, name.as_deref(), &others));
                    if r.clicked() {
                        outbox.send("avatarFromTemplate", json!({ "templateId": id }));
                    }
                }
            });
        },
    );
    if !open {
        panels.close("avatar");
    }
}
