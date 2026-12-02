//! Pictures of this crate's surfaces (the Assets popover, the character and pet editors and the
//! frame importer) for `native/scripts/ui-compare.sh`, which sets them beside the original's.
//!
//!   cargo run -p pa-editor --example ui_shots -- <out-dir> [shot ...]
//!
//! Every surface is drawn by the function the application calls, hosted as `pa-app`'s
//! `editor_host.rs` hosts it, over the bundled art and the names the isolated server sends. No
//! window is opened and no server is contacted.

use std::collections::HashSet;
use std::path::Path;

use pa_assets::ArtStore;
use pa_editor::model::Carry;
use pa_editor::{
    AssetsPanel, Catalog, Category, Editor, GeneratorUi, PickPurpose, assets_panel,
    import::PickedFile,
};
use pa_kit::testing::{Cut, picture, run_pictures};
use pa_kit::tokens::REM;
use pa_shared::templates::{TemplateData, TemplateStore};

/// The repository's bundled art, where the isolated server reads it.
fn art_dir(kind: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../assets")
        .join(kind)
}

/// What the isolated server sends: the bundled characters (only the first one is named), and the
/// six pets with their names and a pet config.
struct World {
    art: ArtStore,
    templates: TemplateStore,
    bundled: HashSet<String>,
}

fn register(art: &ArtStore, dir: &str, id: &str, frame: (u32, u32)) -> Result<(), String> {
    let path = art_dir(dir).join(format!("{id}.png"));
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let img = pa_media::decode_picture(&bytes).map_err(|e| format!("{id}: {e:?}"))?;
    art.register_sheet(
        id,
        img,
        frame.0,
        frame.1,
        Some(format!("/art/{dir}/{id}?v=a")),
    );
    Ok(())
}

fn world() -> Result<World, String> {
    let art = ArtStore::new();
    let mut templates = TemplateStore::new();
    let mut chars = Vec::new();
    let mut bundled = HashSet::new();
    for i in 0..7 {
        let id = format!("char_{i}");
        register(&art, "characters", &id, (16, 32))?;
        chars.push((
            id.clone(),
            TemplateData {
                name: (i == 0).then(|| "Nora".to_owned()),
                ..TemplateData::default()
            },
        ));
        bundled.insert(id);
    }
    templates.set_character_templates(chars);
    let pet = |name: &str| TemplateData {
        name: Some(name.to_owned()),
        pet_config: Some(serde_json::json!({
            "active": true, "minSec": 60, "maxSec": 180, "maxConcurrent": 1,
            "behaviors": { "rest": true, "chase": true, "flee": true, "feedDrink": true, "talk": true },
        })),
        ..TemplateData::default()
    };
    for kind in ["dog", "cat", "bird"] {
        for i in 0..2 {
            register(&art, "pets", &format!("{kind}_{i}"), (16, 16))?;
        }
    }
    templates.set_pet_templates(
        vec![pet("Emma"), pet("DackelPomm")],
        vec![pet("Loui"), pet("Daisy")],
        vec![pet("Rudi"), pet("Frieda")],
    );
    Ok(World {
        art,
        templates,
        bundled,
    })
}

impl World {
    fn cat(&self) -> Catalog<'_> {
        Catalog {
            art: &self.art,
            templates: &self.templates,
            bundled_ids: &self.bundled,
            my_avatar_id: None,
            assets_admin: true,
            viewer_name: Some("shots"),
        }
    }
}

/// The Assets popover as `editor_host.rs` hangs it under the bar.
fn assets_shot(out: &Path, name: &str, pets: bool) -> Result<(), String> {
    let w = world()?;
    let mut state = AssetsPanel::default();
    if pets {
        state.show_pets();
    }
    picture(
        out,
        name,
        Cut::LikeReferenceAt(0.75 * REM, 3.7 * REM),
        |ctx| {
            egui::Area::new(egui::Id::unique("pa-pop-assets"))
                .order(egui::Order::Foreground)
                .constrain(true)
                .default_size(egui::vec2(24.0 * REM, ctx.content_rect().height()))
                .fixed_pos(egui::pos2(0.75 * REM, 3.7 * REM))
                .show(ctx, |ui| {
                    ui.set_width(24.0 * REM);
                    // As pa-app hosts it (editor_host.rs).
                    let max_h = (ctx.content_rect().height() - 4.7 * REM).max(120.0);
                    pa_kit::scroll_panel(ui, "pa-pop-assets", "Assets", max_h, None, |ui| {
                        let _ = assets_panel(ui, &mut state, &w.cat());
                    });
                });
        },
    )
}

/// The editor window at the top right, where `#pa-chars` is.
fn editor_shot(
    out: &Path,
    name: &str,
    category: Category,
    id: &str,
    importer: bool,
    end: bool,
) -> Result<(), String> {
    let w = world()?;
    let mut ed = Editor::open_with(category, Some(id), &w.cat(), &Carry::default())
        .ok_or("the template has no art")?;
    let cut = if importer {
        Cut::LikeReferenceAt(10.0, 68.0)
    } else {
        Cut::LikeReferenceRightAt(1600.0 - 15.0, 74.0)
    };
    if importer {
        let path = art_dir("characters").join("char_6.png");
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        ed.open_import_panel();
        ed.files_picked(
            PickPurpose::ImportFrames,
            vec![PickedFile {
                name: "char_6.png".into(),
                mime: "image/png".into(),
                bytes,
            }],
        );
    }
    if end {
        // the original's `scrollTop` at its end: 1357 px of content in a 802 px box
        ed.scroll_to(555.0);
    }
    picture(out, name, cut, |ctx| {
        let _ = ed.show(ctx, &w.cat());
    })
}

/// The avatar generator, centred in the window like `#pa-cc`.
fn generator_shot(out: &Path, name: &str) -> Result<(), String> {
    let path = out.join("../electron").join(format!("{name}.png"));
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let reference = pa_media::decode_picture(&bytes).map_err(|e| format!("{e:?}"))?;
    let (w, h) = (reference.width as f32, reference.height as f32);
    let (win_w, win_h) = pa_kit::testing::PICTURE_WINDOW;
    let rect = egui::Rect::from_min_size(
        egui::pos2(((win_w - w) / 2.0).round(), ((win_h - h) / 2.0).round()),
        egui::vec2(w, h),
    );
    let mut ui = GeneratorUi::new();
    ui.open();
    picture(out, name, Cut::Rect(rect), |ctx| {
        let _ = ui.show(ctx);
    })
}

fn main() {
    run_pictures(&mut [
        ("assets", &mut |out, name| assets_shot(out, name, false)),
        ("assets-pets", &mut |out, name| assets_shot(out, name, true)),
        ("editor-character", &mut |out, name| {
            editor_shot(out, name, Category::Character, "char_0", false, false)
        }),
        ("editor-pet", &mut |out, name| {
            editor_shot(out, name, Category::Pet, "dog_0", false, false)
        }),
        ("editor-character-end", &mut |out, name| {
            editor_shot(out, name, Category::Character, "char_0", false, true)
        }),
        ("editor-pet-end", &mut |out, name| {
            editor_shot(out, name, Category::Pet, "dog_0", false, true)
        }),
        ("generator", &mut |out, name| generator_shot(out, name)),
        ("editor-import", &mut |out, name| {
            editor_shot(out, name, Category::Character, "char_0", true, false)
        }),
    ]);
}
