//! The editor's views through AccessKit (acceptance 4): the dialogs, the buttons and their strings.
#![allow(missing_docs)]

use std::collections::HashSet;

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use pa_assets::ArtStore;
use pa_editor::model::{Work, encode_sheet};
use pa_editor::sprite::Frame;
use pa_editor::{
    AssetsPanel, AvatarBlock, Catalog, Category, Editor, GeneratorUi, Intent, Leave, PickPurpose,
    assets_panel, avatar_block, start_from_template,
};
use pa_kit::testing::builder;
use pa_media::RgbaImage;
use pa_shared::spec::{CharacterSpec, Play, Track};
use pa_shared::templates::{TemplateData, TemplateStore};

/// Everything a catalog borrows, owned.
struct World {
    art: ArtStore,
    templates: TemplateStore,
    bundled: HashSet<String>,
    my_id: Option<String>,
    admin: bool,
    viewer: Option<String>,
}

fn spec(w: u32, h: u32, tracks: &[(&str, u32, Play)]) -> CharacterSpec {
    CharacterSpec {
        frame_w: w,
        frame_h: h,
        tracks: tracks
            .iter()
            .map(|(n, f, p)| Track {
                name: (*n).to_owned(),
                frames: *f,
                play: *p,
            })
            .collect(),
    }
}

fn sprite_work(frames: usize, w: usize, h: usize, seed: u8) -> Work {
    let mk = |k: u8| -> Vec<Frame> {
        (0..frames)
            .map(|i| {
                let mut f = Frame::empty(w, h);
                f.set(
                    1,
                    1 + (i % 3),
                    [seed.wrapping_add(k), 40 + i as u8, 90, 255],
                );
                f.set(2, 2, [200, seed, k, 255]);
                f
            })
            .collect()
    };
    Work {
        down: mk(0),
        up: mk(1),
        right: mk(2),
        left: Some(mk(3)),
    }
}

fn sheet(frames: usize, w: usize, h: usize, seed: u8) -> RgbaImage {
    encode_sheet(&sprite_work(frames, w, h, seed), w, h)
}

fn world() -> World {
    let art = ArtStore::new();
    let default_tracks = [
        ("walk", 3, Play::PingPong),
        ("typing", 2, Play::Loop),
        ("reading", 2, Play::Loop),
    ];
    let mut chars = Vec::new();
    for (i, name) in [Some("Default"), Some("Dup"), Some("Dup"), None]
        .into_iter()
        .enumerate()
    {
        let id = format!("char_{i}");
        art.register_sheet(
            &id,
            sheet(7, 16, 32, i as u8),
            16,
            32,
            Some(format!("/art/character/{id}?v=a")),
        );
        chars.push((
            id,
            TemplateData {
                name: name.map(str::to_owned),
                spec: Some(spec(16, 32, &default_tracks)),
                ..TemplateData::default()
            },
        ));
    }
    art.register_sheet(
        "pa:alice",
        sheet(7, 16, 32, 9),
        16,
        32,
        Some("/art/character/pa:alice?v=a".into()),
    );
    chars.push((
        "pa:alice".to_owned(),
        TemplateData {
            name: Some("Avatar".into()),
            spec: Some(spec(16, 32, &default_tracks)),
            ..TemplateData::default()
        },
    ));
    let mut templates = TemplateStore::new();
    templates.set_character_templates(chars);
    let pet_spec = spec(
        16,
        16,
        &[
            ("walk", 3, Play::PingPong),
            ("sit", 2, Play::Loop),
            ("idle", 1, Play::Loop),
            ("talk", 2, Play::Loop),
        ],
    );
    art.register_sheet(
        "dog_0",
        sheet(8, 16, 16, 3),
        16,
        16,
        Some("/art/pet/dog_0?v=a".into()),
    );
    art.register_sheet(
        "cat_0",
        sheet(8, 16, 16, 4),
        16,
        16,
        Some("/art/pet/cat_0?v=a".into()),
    );
    let pet = |name: &str| TemplateData {
        name: Some(name.to_owned()),
        spec: Some(pet_spec.clone()),
        ..TemplateData::default()
    };
    templates.set_pet_templates(vec![pet("Emma")], vec![pet("")], vec![]);
    World {
        art,
        templates,
        bundled: ["char_0", "char_1"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        my_id: Some("pa:alice".to_owned()),
        admin: true,
        viewer: Some("Alice".to_owned()),
    }
}

impl World {
    fn cat(&self) -> Catalog<'_> {
        Catalog {
            art: &self.art,
            templates: &self.templates,
            bundled_ids: &self.bundled,
            my_avatar_id: self.my_id.as_deref(),
            assets_admin: self.admin,
            viewer_name: self.viewer.as_deref(),
        }
    }
}

struct EditorApp {
    world: World,
    editor: Editor,
    intents: Vec<Intent>,
}

fn editor_harness(category: Category, id: Option<&str>) -> Harness<'static, EditorApp> {
    let world = world();
    let editor = Editor::open(category, id, &world.cat()).expect("the template exists");
    builder::<EditorApp>((1400.0, 2800.0)).build_ui_state(
        |ui, app| {
            let out = app.editor.show(ui.ctx(), &app.world.cat());
            app.intents.extend(out);
        },
        EditorApp {
            world,
            editor,
            intents: Vec::new(),
        },
    )
}

fn has(h: &Harness<'_, EditorApp>, f: impl Fn(&Intent) -> bool) -> bool {
    h.state().intents.iter().any(f)
}

#[test]
fn editors_30_the_edit_view_has_the_buttons_and_track_rows() {
    let mut h = editor_harness(Category::Character, Some("char_0"));
    h.run();
    for label in [
        "← Back",
        "Save",
        "Export",
        "Clear current frame",
        "⇪ Import frames…",
        "⇩ Import character…",
        "Front",
        "Back",
        "Right",
        "Left",
        "＋ Coffee track",
        "＋ Idle track",
        "＋ Sit track",
        "Onion",
        "✏ Paint",
        "⌫ Erase",
        "⦿ Pick",
        "⬚",
        "⎘",
        "Preview",
        "Size",
    ] {
        let _ = h.get_by_label(label);
    }
    // the pose is a `<select title="Animation shown in the preview">` in the original, not a row
    // of chips; the track rows keep their names
    let _ = h.get_by_label("Animation shown in the preview");
    for l in ["Walk", "Typing", "Reading"] {
        let _ = h.get_by_role_and_label(egui::Role::Label, l);
    }
    // a character category has no pet rows
    assert!(h.query_by_label("Behavior").is_none());
    // frame strip labels come from the spec's tracks: "Walk 1" .. "Reading 2"
    for l in ["Walk 1", "Walk 3", "Typing 1", "Reading 2"] {
        let _ = h.get_by_label(l);
    }
}

#[test]
fn editors_34_save_needs_a_name_and_sends_the_sheet_with_its_header() {
    let mut h = editor_harness(Category::Character, None);
    h.run();
    assert!(
        h.get_by_label("Save").accesskit_node().is_disabled(),
        "a blank has no name"
    );
    h.get_by_label("Name").focus();
    h.get_by_label("Name").type_text("  Hello\tthere ");
    h.run();
    assert!(!h.get_by_label("Save").accesskit_node().is_disabled());
    h.get_by_label("Save").click();
    h.run();
    let sent = h
        .state()
        .intents
        .iter()
        .find_map(|i| match i {
            Intent::SaveAsset {
                asset_type,
                name,
                png,
                header,
                quiet,
            } => Some((
                asset_type.clone(),
                name.clone(),
                png.len(),
                header.clone(),
                *quiet,
            )),
            _ => None,
        })
        .expect("a save was asked for");
    assert_eq!(sent.0, "character");
    assert_eq!(sent.1, "char_4", "the smallest unused char_<n>");
    assert!(sent.2 > 100);
    assert!(sent.3.starts_with("{\"name\":\"Hellothere"), "{}", sent.3);
    assert!(sent.3.contains("\"spec\":{\"frame\":{\"w\":16,\"h\":32}"));
    assert!(!sent.4, "the editor waits for the answer");
}

#[test]
fn editors_42_a_refusal_is_shown_verbatim_and_a_success_clears_dirty() {
    let mut h = editor_harness(Category::Character, Some("char_0"));
    h.run();
    h.get_by_label("＋ Coffee track").click();
    h.run();
    assert!(h.state().editor.session.dirty);
    h.state_mut()
        .editor
        .save_finished(Err("invalid name, spec or pet config".into()));
    h.run();
    let _ = h.get_by_label("Not saved: invalid name, spec or pet config");
    assert!(
        h.state().editor.session.dirty,
        "a refused save leaves dirty set"
    );
    h.state_mut().editor.save_finished(Ok(()));
    h.run();
    let _ = h.get_by_label("Saved Default ✓");
    assert!(!h.state().editor.session.dirty);
}

#[test]
fn editors_33_leaving_a_dirty_editor_asks_to_discard() {
    let mut h = editor_harness(Category::Character, Some("char_0"));
    h.run();
    h.get_by_label("＋ Coffee track").click();
    h.run();
    h.get_by_label("← Back").click();
    h.run();
    assert!(h.query_all_by_label("Discard unsaved changes?").count() >= 1);
    assert!(
        !has(&h, |i| matches!(i, Intent::Back)),
        "nothing leaves while the prompt is up"
    );
    h.get_by_label("Cancel").click();
    h.run();
    assert_eq!(h.query_all_by_label("Discard unsaved changes?").count(), 0);
    assert!(!has(&h, |i| matches!(i, Intent::Back)));
    assert!(h.state().editor.session.dirty, "cancelling keeps the work");
    h.get_by_label("← Back").click();
    h.run();
    h.get_by_label("Discard").click();
    h.run();
    h.run();
    assert!(has(&h, |i| matches!(i, Intent::Back)));
}

#[test]
fn editors_33_a_clean_editor_leaves_without_a_prompt_and_a_press_on_the_world_closes() {
    let mut h = editor_harness(Category::Character, Some("char_0"));
    h.run();
    h.get_by_label("← Back").click();
    h.run();
    h.run();
    assert!(has(&h, |i| matches!(i, Intent::Back)));
    // EDITORS-74: the host's press on the world is request_leave(Close); dirty asks first
    let mut h = editor_harness(Category::Character, Some("char_0"));
    h.run();
    h.get_by_label("＋ Coffee track").click();
    h.run();
    h.state_mut().editor.request_leave(Leave::Close);
    h.run();
    assert!(h.query_all_by_label("Discard unsaved changes?").count() >= 1);
    assert!(!has(&h, |i| matches!(i, Intent::Close)));
}

#[test]
fn editors_41_pet_rows_name_the_species_relation_and_write_the_config() {
    let mut h = editor_harness(Category::Pet, Some("dog_0"));
    h.run();
    for l in [
        "Active",
        "Rest",
        "Feed & drink",
        "Chase cats",
        "Flee birds",
        "Behavior",
    ] {
        let _ = h.get_by_label(l);
    }
    // the behaviours are tick boxes (`<input type=checkbox>`), the Talk pose lives in the select
    assert_eq!(
        h.query_all_by_role_and_label(egui::Role::CheckBox, "Talk")
            .count(),
        1
    );
    assert!(h.query_by_label("Name").is_none(), "a pet derives its name");
    assert!(h.query_by_label("char name").is_none());
    h.get_by_label("Chase cats").click();
    h.run();
    let c = h.state().editor.session.pet_config.unwrap();
    assert!(!c.behaviors.chase);
    assert!(h.state().editor.session.dirty);
    h.get_by_label("Active").click();
    h.run();
    assert!(!h.state().editor.session.pet_config.unwrap().active);
    // a cat hunts birds and is hunted by dogs
    let mut h = editor_harness(Category::Pet, Some("cat_0"));
    h.run();
    let _ = h.get_by_label("Chase birds");
    let _ = h.get_by_label("Flee dogs");
    // Save is enabled for a pet: the name is derived from the slot (cat_0 has no stored name)
    assert!(!h.get_by_label("Save").accesskit_node().is_disabled());
    assert_eq!(h.state().editor.session.name.as_deref(), Some("cat_0"));
}

#[test]
fn editors_43_export_asks_for_both_files_unless_the_layout_is_the_default() {
    let mut h = editor_harness(Category::Character, Some("char_0"));
    h.run();
    h.get_by_label("Export").click();
    h.run();
    let ex = h.state().intents.iter().find_map(|i| match i {
        Intent::Export {
            stem,
            manifest,
            png,
        } => Some((stem.clone(), manifest.clone(), png.len())),
        _ => None,
    });
    let (stem, manifest, n) = ex.expect("export");
    assert_eq!(stem, "Default");
    assert!(manifest.is_none(), "the default layout needs no manifest");
    assert!(n > 100);
    let _ = h.get_by_label("Exported PNG (4 rows: front, back, right, left)");
    h.get_by_label("＋ Coffee track").click();
    h.run();
    h.get_by_label("Export").click();
    h.run();
    let last = h.state().intents.iter().rev().find_map(|i| match i {
        Intent::Export { manifest, .. } => manifest.clone(),
        _ => None,
    });
    assert!(last.unwrap().contains("\"name\": \"coffee\""));
}

#[test]
fn editors_44_import_character_goes_through_a_replace_confirmation() {
    let mut h = editor_harness(Category::Character, Some("char_0"));
    h.run();
    h.get_by_label("⇩ Import character…").click();
    h.run();
    assert!(has(&h, |i| matches!(
        i,
        Intent::PickFiles(PickPurpose::ImportCharacter)
    )));
    // nothing picked that is a png
    h.state_mut()
        .editor
        .files_picked(PickPurpose::ImportCharacter, vec![]);
    h.run();
    let _ = h.get_by_label("Pick the exported .png (plus its .json)");
    // a real sheet: this editor's own export
    let png = {
        let s = &h.state().editor.session;
        s.sheet_png().unwrap()
    };
    h.state_mut().editor.files_picked(
        PickPurpose::ImportCharacter,
        vec![pa_editor::import::PickedFile {
            name: "x.png".into(),
            mime: "image/png".into(),
            bytes: png,
        }],
    );
    h.run();
    let _ = h.get_by_label("Replace Default with x.png?");
    h.get_by_label("Replace").click();
    h.run();
    let _ = h.get_by_label("Imported 7 frames · default layout ✓");
    assert!(h.state().editor.session.dirty);
}

#[test]
fn editors_45_the_frame_importer_opens_and_names_its_target() {
    let mut h = editor_harness(Category::Character, Some("char_0"));
    h.run();
    h.get_by_label("⇪ Import frames…").click();
    h.run();
    for l in [
        "Import from PNG",
        "→ Front · Walk 1",
        "Load PNG…",
        "zoom",
        "Cell width",
        "Offset x",
        "Gap y",
    ] {
        let _ = h.get_by_label(l);
    }
    h.get_by_label("Load PNG…").click();
    h.run();
    assert!(has(&h, |i| matches!(
        i,
        Intent::PickFiles(PickPurpose::ImportFrames)
    )));
    // a failed decode keeps what was loaded and says so
    h.state_mut().editor.files_picked(
        PickPurpose::ImportFrames,
        vec![pa_editor::import::PickedFile {
            name: "bad".into(),
            mime: String::new(),
            bytes: b"nope".to_vec(),
        }],
    );
    h.run();
    let _ = h.get_by_label("Could not load image");
}

#[test]
fn editors_31_the_gallery_lists_cards_with_edit_copy_delete_or_reset() {
    let world = world();
    let editor = Editor::open_gallery(Category::Character, &world.cat());
    let mut h = builder::<EditorApp>((1400.0, 2800.0)).build_ui_state(
        |ui, app| {
            let out = app.editor.show(ui.ctx(), &app.world.cat());
            app.intents.extend(out);
        },
        EditorApp {
            world,
            editor,
            intents: Vec::new(),
        },
    );
    h.run();
    for l in ["Characters", "Avatars", "Pets", "＋ New", "Close"] {
        let _ = h.get_by_label(l);
    }
    // two skins share the name Dup, so the id is appended; an unnamed one shows its id
    for l in ["Default", "Dup (char_1)", "Dup (char_2)", "char_3"] {
        let _ = h.get_by_label_contains(l);
    }
    // EDITORS-32: + New opens the copy-from dialog
    h.get_by_label("＋ New").click();
    h.run();
    let _ = h.get_by_label("New character — copy from");
    let _ = h.get_by_label("Blank");
    h.get_by_label("Blank").click();
    h.run();
    h.run();
    let _ = h.get_by_label("← Back");
    assert_eq!(h.state().editor.session.id, "char_4");
}

// ---- the Assets panel, Settings blocks, generator ---------------------------------------------------

struct PanelApp {
    world: World,
    panel: AssetsPanel,
    block: AvatarBlock,
    intents: Vec<Intent>,
}

fn panel_harness(world: World) -> Harness<'static, PanelApp> {
    builder::<PanelApp>((900.0, 900.0)).build_ui_state(
        |ui, app| {
            let cat = app.world.cat();
            app.intents.extend(assets_panel(ui, &mut app.panel, &cat));
        },
        PanelApp {
            world,
            panel: AssetsPanel::default(),
            block: AvatarBlock::default(),
            intents: Vec::new(),
        },
    )
}

#[test]
fn ui_81_the_assets_panel_lists_avatars_with_delete_or_reset() {
    let mut h = panel_harness(world());
    h.run();
    for l in ["Avatars", "Pets", "＋ New avatar"] {
        let _ = h.get_by_label(l);
    }
    // the gallery's skins by id; the player's own avatar is not offered
    for l in ["char_0", "char_1", "char_2", "char_3"] {
        let _ = h.get_by_label(l);
    }
    assert!(h.query_by_label("pa:alice").is_none());
    // char_0 and char_1 are bundled (Reset), char_2 and char_3 are custom (Delete)
    assert_eq!(h.query_all_by_label("Reset").count(), 2);
    assert_eq!(h.query_all_by_label("Delete").count(), 2);
    assert_eq!(h.query_all_by_label("Copy").count(), 4);
    assert_eq!(h.query_all_by_label("Edit").count(), 4);
    h.get_by_label("＋ New avatar").click();
    h.run();
    assert!(h.state().intents.contains(&Intent::OpenEditor {
        category: Category::Character,
        template: None
    }));
}

#[test]
fn editors_46_delete_and_reset_confirm_with_the_curly_quoted_name_then_send_delete_asset() {
    let mut h = panel_harness(world());
    h.run();
    // Delete (custom char_2)
    h.query_all_by_label("Delete").next().unwrap().click();
    h.run();
    let _ = h.get_by_label("Delete \u{201c}char_2\u{201d}?");
    // Cancel sends nothing
    h.get_by_label("Cancel").click();
    h.run();
    assert!(
        h.state()
            .intents
            .iter()
            .all(|i| !matches!(i, Intent::Send(_)))
    );
    h.query_all_by_label("Delete").next().unwrap().click();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    h.run();
    assert!(
        h.state()
            .intents
            .contains(&Intent::Send(pa_net::ClientMsg::DeleteAsset {
                asset_type: "character".into(),
                name: "char_2".into()
            }))
    );
    // Reset (bundled char_0): the message names the action and the quotes are curly
    h.query_all_by_label("Reset").next().unwrap().click();
    h.run();
    let _ = h.get_by_label("Reset \u{201c}char_0\u{201d}?");
    h.key_press(egui::Key::Enter);
    h.run();
    h.run();
    assert!(
        h.state()
            .intents
            .contains(&Intent::Send(pa_net::ClientMsg::DeleteAsset {
                asset_type: "character".into(),
                name: "char_0".into()
            }))
    );
}

#[test]
fn ui_81_pets_are_reset_never_deleted_and_an_empty_list_says_none_yet() {
    let mut h = panel_harness(world());
    h.state_mut().panel.show_pets();
    h.run();
    // the pet's display name, else "<kind> <variant>"
    let _ = h.get_by_label("Emma");
    let _ = h.get_by_label("cat 0");
    assert!(h.query_by_label("Delete").is_none());
    assert!(h.query_by_label("Copy").is_none(), "Copy is for avatars");
    assert!(
        h.query_by_label("＋ New avatar").is_none(),
        "pets cannot be created"
    );
    assert_eq!(h.query_all_by_label("Reset").count(), 2);
    // no art yet: the list is empty
    let mut w = world();
    w.art = ArtStore::new();
    let mut h = panel_harness(w);
    h.run();
    let _ = h.get_by_label("None yet.");
}

#[test]
fn ui_81_the_panel_is_for_assets_admins_only() {
    let mut w = world();
    w.admin = false;
    let mut h = panel_harness(w);
    h.run();
    assert!(h.query_by_label("＋ New avatar").is_none());
    assert!(h.query_by_label("Avatars").is_none());
}

#[test]
fn editors_47_copy_saves_under_the_next_free_id_without_opening_the_editor() {
    let mut h = panel_harness(world());
    h.run();
    h.query_all_by_label("Copy").next().unwrap().click();
    h.run();
    let c = h.state().intents.iter().find_map(|i| match i {
        Intent::SaveAsset {
            asset_type,
            name,
            header,
            quiet,
            png,
        } => Some((
            asset_type.clone(),
            name.clone(),
            header.clone(),
            *quiet,
            png.len(),
        )),
        _ => None,
    });
    let (t, name, header, quiet, n) = c.expect("a copy was saved");
    assert_eq!(
        (t.as_str(), name.as_str(), quiet),
        ("character", "char_4", true)
    );
    assert!(
        header.starts_with("{\"name\":\"Default\",\"spec\":"),
        "{header}"
    );
    assert!(n > 100);
    assert!(
        h.state()
            .intents
            .iter()
            .all(|i| !matches!(i, Intent::OpenEditor { .. }))
    );
}

#[test]
fn editors_73_the_avatar_block_enables_edit_only_with_art_and_hides_save_as_template() {
    let run = |world: World| {
        let mut h = builder::<PanelApp>((700.0, 500.0)).build_ui_state(
            |ui, app| {
                let cat = app.world.cat();
                app.intents.extend(avatar_block(ui, &mut app.block, &cat));
            },
            PanelApp {
                world,
                panel: AssetsPanel::default(),
                block: AvatarBlock::default(),
                intents: Vec::new(),
            },
        );
        h.run();
        h
    };
    let mut h = run(world());
    for l in ["Your avatar", "✨ Create", "✏ Edit", "Save as template"] {
        let _ = h.get_by_label(l);
    }
    let _ = h.get_by_label(
        "Your avatar is your own copy — editing or deleting a template never changes it.",
    );
    assert!(!h.get_by_label("✏ Edit").accesskit_node().is_disabled());
    h.get_by_label("✨ Create").click();
    h.run();
    h.get_by_label("✏ Edit").click();
    h.run();
    assert!(h.state().intents.contains(&Intent::OpenGenerator));
    assert!(h.state().intents.contains(&Intent::EditAvatar));
    // EDITORS-49: Save as template prompts with the viewer's name, max 16, confirm Save
    h.get_by_label("Save as template").click();
    h.run();
    let _ = h.get_by_label("Name for the new template:");
    h.get_by_label("Save").click();
    h.run();
    h.run();
    assert!(
        h.state()
            .intents
            .contains(&Intent::Send(pa_net::ClientMsg::AvatarToTemplate(
                "Alice".into()
            )))
    );

    // no art for the owned avatar: Edit and Save as template are disabled
    let w = world();
    w.art.forget_sheet("pa:alice");
    let h = run(w);
    assert!(h.get_by_label("✏ Edit").accesskit_node().is_disabled());
    assert!(
        h.get_by_label("Save as template")
            .accesskit_node()
            .is_disabled()
    );
    // not an assets admin: Save as template is hidden
    let mut w = world();
    w.admin = false;
    let h = run(w);
    assert!(h.query_by_label("Save as template").is_none());
    let _ = h.get_by_label("✨ Create");
}

#[test]
fn editors_49_save_as_template_cancel_sends_nothing() {
    let mut h = builder::<PanelApp>((700.0, 500.0)).build_ui_state(
        |ui, app| {
            let cat = app.world.cat();
            app.intents.extend(avatar_block(ui, &mut app.block, &cat));
        },
        PanelApp {
            world: world(),
            panel: AssetsPanel::default(),
            block: AvatarBlock::default(),
            intents: Vec::new(),
        },
    );
    h.run();
    h.get_by_label("Save as template").click();
    h.run();
    h.get_by_label("Cancel").click();
    h.run();
    h.run();
    assert!(
        h.state()
            .intents
            .iter()
            .all(|i| !matches!(i, Intent::Send(_)))
    );
}

#[test]
fn editors_72_start_from_a_template_offers_gallery_skins_only_and_sends_the_id() {
    let mut h = builder::<PanelApp>((700.0, 300.0)).build_ui_state(
        |ui, app| {
            let cat = app.world.cat();
            app.intents.extend(start_from_template(ui, &cat));
        },
        PanelApp {
            world: world(),
            panel: AssetsPanel::default(),
            block: AvatarBlock::default(),
            intents: Vec::new(),
        },
    );
    h.run();
    let _ = h.get_by_label("Start from a template");
    // each swatch is named by its skin label; the player's own avatar is not offered
    assert!(h.query_by_label("Avatar").is_none());
    assert!(h.query_by_label("pa:alice").is_none());
    h.get_by_label("Default").click();
    h.run();
    h.get_by_label("Dup (char_2)").click();
    h.run();
    assert_eq!(
        h.state().intents,
        vec![
            Intent::Send(pa_net::ClientMsg::AvatarFromTemplate("char_0".into())),
            Intent::Send(pa_net::ClientMsg::AvatarFromTemplate("char_2".into())),
        ]
    );
}

#[test]
fn editors_75_the_generator_keeps_its_state_and_saves_quietly() {
    struct G {
        g: GeneratorUi,
        intents: Vec<Intent>,
    }
    let mut h = builder::<G>((1200.0, 900.0)).build_ui_state(
        |ui, s| {
            let out = s.g.show(ui.ctx());
            s.intents.extend(out);
        },
        G {
            g: GeneratorUi::new(),
            intents: Vec::new(),
        },
    );
    h.run();
    assert!(
        h.query_by_label("✨ Create Character").is_none(),
        "closed until opened"
    );
    h.state_mut().g.open();
    h.run();
    for l in [
        "✨ Create Character",
        "Close",
        "↓",
        "→",
        "↑",
        "←",
        "🚶 Walk",
        "🧍 Idle",
        "⌨ Typing",
        "📖 Reading",
        "☕ Coffee",
        "Cancel",
        "✎ Edit pixels",
        "✔ Save as my avatar",
        "Saves as your avatar. Your display name is set in Settings.",
    ] {
        let _ = h.get_by_label(l);
    }
    // initial state: skin 0, hair 0, outfit 0, facing down, walk
    let st = h.state().g.state.clone();
    assert_eq!(
        (st.sel.skin, st.sel.hair, st.sel.outfit, st.track.as_str()),
        (0, 0, 0, "walk")
    );
    h.get_by_label("←").click();
    h.get_by_label("☕ Coffee").click();
    h.run();
    h.get_by_label("Cancel").click();
    h.run();
    assert!(!h.state().g.is_open());
    // persistence between opens
    h.state_mut().g.open();
    h.run();
    assert_eq!(h.state().g.state.track, "coffee");
    assert_eq!(
        h.state().g.state.facing,
        pa_editor::generator::FacingOrLeft::Left
    );
    // Save: a quiet avatar save with {name:"Avatar", spec}, then closed
    h.get_by_label("✔ Save as my avatar").click();
    h.run();
    h.run();
    let (header, quiet) = h
        .state()
        .intents
        .iter()
        .find_map(|i| match i {
            Intent::SaveAvatar { header, quiet, .. } => Some((header.clone(), *quiet)),
            _ => None,
        })
        .expect("saved");
    assert!(quiet);
    assert!(
        header.starts_with("{\"name\":\"Avatar\",\"spec\":{\"frame\":{\"w\":32,\"h\":32}"),
        "{header}"
    );
    assert!(!h.state().g.is_open());
    // Edit pixels: the save, then the composed data itself
    h.state_mut().g.open();
    h.run();
    h.get_by_label("✎ Edit pixels").click();
    h.run();
    h.run();
    let n_save = h
        .state()
        .intents
        .iter()
        .filter(|i| matches!(i, Intent::SaveAvatar { .. }))
        .count();
    assert_eq!(n_save, 2);
    let composed = h.state().intents.iter().find_map(|i| match i {
        Intent::EditPixels { composed } => Some(composed.clone()),
        _ => None,
    });
    let composed = composed.expect("edit pixels asks to open the editor on the composed data");
    assert_eq!(composed.work.down.len(), 12);
    // and the editor opens on exactly that (DEV-ED-3), not on whatever sheet was registered
    let w = world();
    let ed = Editor::open_composed("pa:alice", &composed);
    assert_eq!(ed.session.work.down, composed.work.down);
    assert_eq!((ed.session.w, ed.session.h), (32, 32));
    assert_eq!(ed.session.name.as_deref(), Some("Avatar"));
    drop(w);
}
