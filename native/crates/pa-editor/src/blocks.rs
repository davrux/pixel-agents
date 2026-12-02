//! The editor's entries in other panels: Settings → "Your avatar" (EDITORS-73, UI-46, EDITORS-49),
//! "Start from a template" (EDITORS-72, UI-47) and the Assets panel (UI-81, EDITORS-46, 47).

use egui::{Align, Color32, Layout, Rect, Sense, Ui, vec2};
use pa_kit::dialogs::{self, DialogKind, DialogOpts, DialogResult, Outcome};
use pa_kit::tokens::*;
use pa_kit::{ButtonKind, ModalStack, btn, chip_on, house_label, house_paragraph, list_row, thumb};

use crate::catalog::Catalog;
use crate::gfx::Textures;
use crate::model::{new_char_id, skin_label, spec_json};
use crate::sprite::Frame;
use crate::{Category, Intent};

/// The hint under the avatar block.
pub const AVATAR_HINT: &str =
    "Your avatar is your own copy — editing or deleting a template never changes it.";

/// `.pa-list-row .nm` colour (#f0eeea), a shade off the body text.
const ROW_NAME: Color32 = Color32::from_rgb(0xf0, 0xee, 0xea);
/// A `.pa-b` in a list row: 17 px type with 0.35 rem padding and the 2 px border.
const ROW_BUTTON_H: f32 = 37.0;

/// A frame at a scale as a `.pa-thumb`-less picture: allocates and paints.
fn picture(ui: &mut Ui, tex: &Textures, f: &Frame, size: egui::Vec2) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    crate::gfx::paint_frame(ui, tex, f, rect, egui::Color32::WHITE);
    resp
}

// ---- Settings: Your avatar ---------------------------------------------------------------------

/// The texture of a sheet's thumbnail (its front standing frame), from the cache every swatch of
/// this crate shares; `None` without a sheet. To be asked on every frame that draws it: the cache
/// is bounded and drops what was not used lately.
pub fn thumbnail_texture(ctx: &egui::Context, cat: &Catalog, id: &str) -> Option<egui::TextureId> {
    let f = cat.thumbnail(id)?;
    Some(Textures::of(ctx).frame(ctx, &f))
}

/// State of the `Your avatar` block: the `Save as template` prompt.
#[derive(Default)]
pub struct AvatarBlock {
    modals: ModalStack,
    prompt: Option<Outcome>,
}

/// Settings → `Your avatar`: the preview, `✨ Create`, `✏ Edit`, `Save as template` and the hint.
pub fn avatar_block(ui: &mut Ui, state: &mut AvatarBlock, cat: &Catalog) -> Vec<Intent> {
    let mut out = Vec::new();
    let tex = Textures::of(ui.ctx());
    house_label(ui, "Your avatar", 16.0, DIM);
    let has_art = cat.my_avatar_has_art();
    ui.horizontal(|ui| {
        // front standing frame, 4 rem high, width by the art's aspect
        let thumb = cat.my_avatar_id.and_then(|id| cat.thumbnail(id));
        match thumb {
            Some(f) => {
                let h = 4.0 * REM;
                let w = (h * f.w as f32 / f.h.max(1) as f32).round();
                picture(ui, &tex, &f, vec2(w, h));
            }
            None => {
                ui.allocate_exact_size(vec2(2.0 * REM, 4.0 * REM), Sense::hover());
            }
        }
        if btn(ui, "✨ Create", ButtonKind::Normal, false).clicked() {
            out.push(Intent::OpenGenerator);
        }
        ui.add_enabled_ui(has_art, |ui| {
            if btn(ui, "✏ Edit", ButtonKind::Normal, false).clicked() {
                out.push(Intent::EditAvatar);
            }
            if cat.assets_admin && btn(ui, "Save as template", ButtonKind::Normal, false).clicked()
            {
                let o = dialogs::outcome();
                let initial = cat
                    .viewer_name
                    .filter(|n| !n.is_empty())
                    .unwrap_or("My Avatar");
                let modal = dialogs::build(
                    DialogKind::Prompt {
                        initial: initial.to_owned(),
                    },
                    "Save as template",
                    "Name for the new template:",
                    DialogOpts {
                        ok_label: Some("Save".to_owned()),
                        max_utf16: Some(16),
                        ..DialogOpts::default()
                    },
                    o.clone(),
                );
                state.modals.push(modal);
                state.prompt = Some(o);
            }
        });
    });
    house_paragraph(ui, AVATAR_HINT, 14.0, DIM);
    let mut kit = Vec::new();
    state.modals.show(ui.ctx(), &mut kit);
    out.extend(kit.into_iter().map(Intent::Kit));
    if let Some(o) = &state.prompt {
        let answer = o
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(a) = answer {
            state.prompt = None;
            // a cancel sends nothing; an empty name falls back inside the room on the server
            if let DialogResult::Ok(v) = a {
                let name = v.into_iter().next().unwrap_or_default();
                out.push(Intent::Send(pa_net::ClientMsg::AvatarToTemplate(name)));
            }
        }
    }
    out
}

// ---- Settings: Start from a template ------------------------------------------------------------

/// Settings → `Start from a template`: one swatch per gallery skin (no `pa:` ones, no random tile,
/// nothing highlighted); a click sends `avatarFromTemplate {templateId}`.
pub fn start_from_template(ui: &mut Ui, cat: &Catalog) -> Vec<Intent> {
    let mut out = Vec::new();
    let tex = Textures::of(ui.ctx());
    house_label(ui, "Start from a template", 16.0, DIM);
    let entries = cat.gallery_characters();
    let all: Vec<(String, Option<String>)> = entries
        .iter()
        .map(|e| (e.id.clone(), e.data.name.clone()))
        .collect();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.4 * REM, 0.4 * REM);
        for e in &entries {
            let Some(f) = cat.thumbnail(&e.id) else {
                continue;
            };
            let id = tex.frame(ui.ctx(), &f);
            let label = skin_label(&e.id, e.data.name.as_deref(), &all);
            let r = thumb(ui, id, vec2(f.w as f32 * 2.0, f.h as f32 * 2.0), false);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
            let r = r.on_hover_text(&label);
            if r.clicked() {
                out.push(Intent::Send(pa_net::ClientMsg::AvatarFromTemplate(
                    e.id.clone(),
                )));
            }
        }
    });
    out
}

// ---- The Assets panel -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Avatars,
    Pets,
}

enum Pending {
    Delete {
        asset_type: &'static str,
        id: String,
    },
}

/// State of the Assets panel: the tab (in memory, not persisted) and its confirmations.
#[derive(Default)]
pub struct AssetsPanel {
    tab: Tab,
    modals: ModalStack,
    pending: Vec<(Outcome, Pending)>,
}

impl AssetsPanel {
    /// Whether a confirmation is up.
    pub fn dialog_open(&self) -> bool {
        self.modals.is_open()
    }

    /// Switches to the `Pets` chip (tests and deep links).
    pub fn show_pets(&mut self) {
        self.tab = Tab::Pets;
    }
}

/// The Assets panel body (`renderCharAssets`): `Avatars` / `Pets` chips, `＋ New avatar`, and a row
/// per entity with `Edit`, `Copy` (avatars) and `Delete` or `Reset`. Nothing is drawn for a viewer
/// who is not an assets admin.
pub fn assets_panel(ui: &mut Ui, state: &mut AssetsPanel, cat: &Catalog) -> Vec<Intent> {
    let mut out = Vec::new();
    if !cat.assets_admin {
        return out;
    }
    let tex = Textures::of(ui.ctx());
    // Blocks sit flush against each other: the gaps are the stylesheet's own margins.
    ui.spacing_mut().item_spacing = vec2(0.4 * REM, 0.0);
    ui.horizontal(|ui| {
        if chip_on(ui, "Avatars", state.tab == Tab::Avatars).clicked() {
            state.tab = Tab::Avatars;
        }
        if chip_on(ui, "Pets", state.tab == Tab::Pets).clicked() {
            state.tab = Tab::Pets;
        }
    });
    // `.pa-chips{margin-bottom:0.8rem}`
    ui.add_space(0.8 * REM);
    if state.tab == Tab::Avatars && btn(ui, "＋ New avatar", ButtonKind::Primary, true).clicked() {
        out.push(Intent::OpenEditor {
            category: Category::Character,
            template: None,
        });
    }
    // (id, name shown, bundled)
    let rows: Vec<(String, String, bool)> = match state.tab {
        Tab::Avatars => cat
            .gallery_characters()
            .into_iter()
            .map(|e| {
                let bundled = cat.bundled_ids.contains(&e.id);
                (e.id.clone(), e.id, bundled)
            })
            .collect(),
        Tab::Pets => cat
            .pets_with_art()
            .into_iter()
            .map(|(k, v, e)| {
                let name = e
                    .data
                    .name
                    .clone()
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| format!("{} {}", k.as_str(), v));
                (e.id, name, true)
            })
            .collect(),
    };
    if rows.is_empty() {
        house_label(ui, "None yet.", 16.0, DIM);
    }
    let asset_type = if state.tab == Tab::Pets {
        "pet"
    } else {
        "character"
    };
    for (id, name, bundled) in &rows {
        list_row(ui, false, |ui| {
            // Every row is as tall as its buttons (37 px), whatever the thumbnail or the name:
            // `align-items:center` in the original, so the row has one height per kind.
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = vec2(0.55 * REM, 0.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), ROW_BUTTON_H),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if *bundled {
                            if btn(ui, "Reset", ButtonKind::Normal, false)
                                .on_hover_text("Revert to the bundled default")
                                .clicked()
                            {
                                confirm(state, "Reset", name, false, asset_type, id);
                            }
                        } else if btn(ui, "Delete", ButtonKind::Danger, false)
                            .on_hover_text("Delete this custom skin")
                            .clicked()
                        {
                            confirm(state, "Delete", name, true, asset_type, id);
                        }
                        if state.tab == Tab::Avatars
                            && btn(ui, "Copy", ButtonKind::Normal, false).clicked()
                            && let Some(i) = copy_intent(cat, id)
                        {
                            out.push(i);
                        }
                        if btn(ui, "Edit", ButtonKind::Normal, false).clicked() {
                            out.push(Intent::OpenEditor {
                                category: if state.tab == Tab::Pets {
                                    Category::Pet
                                } else {
                                    Category::Character
                                },
                                template: Some(id.clone()),
                            });
                        }
                        // What is left of the row, read left to right: the thumbnail, then the
                        // name (`.nm{flex:1}`), which takes the room the buttons leave.
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            if let Some(f) = cat.thumbnail(id) {
                                // `.pa-thumb`: the canvas sits at the top of a box 4 px taller
                                // than it is (the inline canvas's descender gap).
                                let (rect, _) = ui.allocate_exact_size(
                                    vec2(f.w as f32, f.h as f32 + 4.0),
                                    Sense::hover(),
                                );
                                // Chromium rounds a half pixel of centring down onto the
                                // grid where egui would round it up.
                                let odd = (ROW_BUTTON_H - rect.height()).rem_euclid(2.0) != 0.0;
                                let top = rect.min + vec2(0.0, if odd { 0.5 } else { 0.0 });
                                crate::gfx::paint_frame(
                                    ui,
                                    &tex,
                                    &f,
                                    Rect::from_min_size(top, vec2(f.w as f32, f.h as f32)),
                                    egui::Color32::WHITE,
                                );
                            }
                            pa_kit::user_text_ext(
                                ui,
                                &pa_kit::RichText::plain(name),
                                &pa_kit::UserTextOpts {
                                    size: 20.0,
                                    line_height: 20.0,
                                    color: ROW_NAME,
                                    wrap: false,
                                    selectable: false,
                                    ..pa_kit::UserTextOpts::default()
                                },
                                &mut Vec::new(),
                            );
                        });
                    },
                );
                // The 1 px rule `list_row` paints is the row's own last pixel (`border-bottom`).
                ui.add_space(1.0);
            });
        });
    }
    let mut kit = Vec::new();
    state.modals.show(ui.ctx(), &mut kit);
    out.extend(kit.into_iter().map(Intent::Kit));
    let mut i = 0;
    while i < state.pending.len() {
        let answer = state.pending[i]
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        match answer {
            None => i += 1,
            Some(a) => {
                let (_, p) = state.pending.remove(i);
                if matches!(a, DialogResult::Ok(_)) {
                    let Pending::Delete { asset_type, id } = p;
                    out.push(Intent::Send(pa_net::ClientMsg::DeleteAsset {
                        asset_type: asset_type.to_owned(),
                        name: id,
                    }));
                }
            }
        }
    }
    out
}

/// `Delete “<name>”?` / `Reset “<name>”?` (U+201C and U+201D), confirm label the action, danger
/// only for Delete.
fn confirm(
    state: &mut AssetsPanel,
    action: &str,
    name: &str,
    danger: bool,
    asset_type: &'static str,
    id: &str,
) {
    let o = dialogs::outcome();
    let msg = format!("{action} \u{201c}{name}\u{201d}?");
    state
        .modals
        .push(dialogs::confirm(action, &msg, action, danger, o.clone()));
    state.pending.push((
        o,
        Pending::Delete {
            asset_type,
            id: id.to_owned(),
        },
    ));
}

/// `Copy`: the template saved under the next free `char_<n>` (lowest unused over ALL templates)
/// through the admin route, without opening the editor. `None` when the template has no art.
pub fn copy_intent(cat: &Catalog, id: &str) -> Option<Intent> {
    let t = cat.template(id)?;
    let ids: Vec<String> = cat
        .templates
        .character_templates()
        .unwrap_or(&[])
        .iter()
        .map(|(i, _)| i.clone())
        .collect();
    let new_id = new_char_id(&ids);
    let (w, h) = t.work.down.first().map_or((16, 32), |f| (f.w, f.h));
    let png = pa_media::encode_png(&crate::model::encode_sheet(&t.work, w, h)).ok()?;
    // DEV-ED-4: an unnamed skin is copied under its id; the TS sent an empty name, which the
    // server refuses, so the copy silently never appeared.
    let name = t
        .name
        .clone()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| id.to_owned());
    let spec = t.spec.as_ref().map(spec_json);
    let pet = t
        .pet_config
        .as_ref()
        .map(|v| crate::model::pet_config_json(&pa_shared::spec::resolve_pet_config(Some(v))));
    let header = pa_net::routes::art::sheet_header(&name, spec.as_deref(), pet.as_deref());
    Some(Intent::SaveAsset {
        asset_type: "character".into(),
        name: new_id,
        png,
        header,
        quiet: true,
    })
}
