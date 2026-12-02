//! The character, pet and avatar editors, the avatar generator and the Assets panel (EDITORS-*),
//! hosted by the application.
//!
//! `pa-editor` owns the edit model and the views and returns intents; this file executes them: the
//! two art saves (`POST /art/avatar`, `POST /art/asset/<type>/<name>`, both with the sheet as the
//! body), the export and the import pickers, the room messages, and the menu change an editor
//! that is asked to leave is waiting for (`MenuState::apply_menu`).
//!
//! The Assets panel is a popover that `pa-ui-menus` owns only the button of; it is drawn here, under
//! the top bar, like the Audio one.

use pa_assets::ArtStore;
use pa_editor::{
    AssetsPanel, Catalog, Category, Editor, GeneratorUi, Intent, Leave, PickPurpose,
    import::PickedFile,
};
use pa_scene::SceneView;
use pa_ui_menus::Popover;

use crate::hooks::Answer;
use crate::session::AppEvent;
use crate::window::App;

/// What the editors' views ask for.
pub type Intents = Vec<Intent>;

/// The editors of the application.
#[derive(Default)]
pub struct EditorHost {
    /// The editor window, while one is open.
    pub editor: Option<Editor>,
    /// The avatar generator overlay.
    pub generator: GeneratorUi,
    /// The Assets popover's state.
    pub assets: AssetsPanel,
    /// Where `Back` goes: the Assets popover (true) or Settings.
    back_to_assets: bool,
    /// The menu change a pending leave is waiting to apply.
    after_leave: Option<Popover>,
    /// Carried between editor sessions (frame size, direction, pose).
    carry: pa_editor::model::Carry,
}

/// What a worker reports about a save.
#[derive(Debug)]
pub enum EditorAnswer {
    /// A non-quiet save finished.
    Saved(Result<(), String>),
}

fn catalog<'a>(
    view: &'a SceneView,
    art: &'a ArtStore,
    bundled: &'a std::collections::HashSet<String>,
) -> Catalog<'a> {
    let who = pa_ui_menus::Who::of(view);
    Catalog {
        art,
        templates: &view.templates,
        bundled_ids: bundled,
        my_avatar_id: view.my_avatar_id.as_deref(),
        assets_admin: who.assets_admin(),
        viewer_name: view.identity.as_ref().map(|i| i.username.as_str()),
    }
}

impl App {
    /// The skin swatches of Settings (`Your avatar`, `Start from a template`, `Agents' avatar`):
    /// the front standing frame of every character sheet, as a texture.
    ///
    /// Only while Settings is open, and from the cache the editor's own thumbnails use
    /// (`gfx::Textures`, keyed by content and bounded). It is asked every frame on purpose: that
    /// cache drops what was not used lately, and a swatch holding the id of a dropped texture
    /// would draw nothing.
    pub(crate) fn refresh_skin_thumbs(
        &mut self,
        ctx: &egui::Context,
        view: &SceneView,
        art: &ArtStore,
    ) {
        self.menus.thumbs.clear();
        if self.menus.open != Popover::Settings {
            return;
        }
        let bundled = std::collections::HashSet::new();
        let cat = catalog(view, art, &bundled);
        let templates = view.templates.character_templates().unwrap_or(&[]);
        let ids = templates
            .iter()
            .map(|(id, _)| id.as_str())
            .chain(view.my_avatar_id.as_deref());
        for id in ids {
            if self.menus.thumbs.contains_key(id) {
                continue;
            }
            if let Some(t) = pa_editor::thumbnail_texture(ctx, &cat, id) {
                self.menus.thumbs.insert(id.to_owned(), t);
            }
        }
    }

    /// Draws the editor window, the generator and the Assets popover. Returns what they asked for.
    pub(crate) fn show_editors(
        &mut self,
        ctx: &egui::Context,
        view: &SceneView,
        art: &ArtStore,
    ) -> Intents {
        let bundled: std::collections::HashSet<String> =
            view.bundled_skin_ids.iter().cloned().collect();
        let cat = catalog(view, art, &bundled);
        let mut out = Vec::new();
        if let Some(e) = &mut self.editors.editor {
            e.assets_changed(&cat);
            out.extend(e.show(ctx, &cat));
        }
        if self.editors.generator.is_open() {
            out.extend(self.editors.generator.show(ctx));
        }
        if self.menus.open == Popover::Assets {
            use pa_kit::tokens::REM;
            let state = &mut self.editors.assets;
            let mut closed = false;
            let mut inner = Vec::new();
            // A `.pa-panel` popover like the others: the head stays, a long list scrolls.
            let screen = ctx.content_rect();
            let max_h = (screen.height() - 4.7 * REM).max(120.0);
            let area = egui::Area::new(egui::Id::unique("pa-pop-assets"))
                .order(egui::Order::Foreground)
                .constrain(true)
                .default_size(egui::vec2(24.0 * REM, screen.height()))
                .fixed_pos(egui::pos2(0.75 * REM + self.menus.bar.dock_l, 3.7 * REM))
                .show(ctx, |ui| {
                    ui.set_width(24.0 * REM);
                    closed =
                        pa_kit::scroll_panel(ui, "pa-pop-assets", "Assets", max_h, None, |ui| {
                            inner = pa_editor::assets_panel(ui, state, &cat);
                        });
                });
            self.menus.exempt.push(area.response.rect);
            if closed {
                self.menus.open = Popover::None;
            }
            out.extend(inner);
        }
        out
    }

    fn with_catalog<R>(&mut self, f: impl FnOnce(&Catalog) -> R) -> Option<R> {
        let r = self.win.as_ref()?;
        let view = r.engine.world.scene.view();
        let bundled: std::collections::HashSet<String> =
            view.bundled_skin_ids.iter().cloned().collect();
        let cat = catalog(view, &r.engine.world.art, &bundled);
        Some(f(&cat))
    }

    fn open_editor(&mut self, category: Category, template: Option<String>, from_assets: bool) {
        let carry = self.editors.carry.clone();
        let ed =
            self.with_catalog(|cat| Editor::open_with(category, template.as_deref(), cat, &carry));
        match ed.flatten() {
            Some(e) => {
                self.editors.editor = Some(e);
                self.editors.back_to_assets = from_assets;
                self.menus.editor_open = true;
                self.menus.open = Popover::None;
            }
            None => self.say_status("That template has no art yet."),
        }
    }

    /// Settings `✏ Edit`: the own avatar.
    pub(crate) fn open_avatar_editor(&mut self) {
        let id = self
            .win
            .as_ref()
            .and_then(|r| r.engine.world.scene.view().my_avatar_id.clone());
        match id {
            Some(id) => self.open_editor(Category::Avatar, Some(id), false),
            None => self.say_status("Your avatar has no art yet: use Create first."),
        }
    }

    /// Settings `✨ Create`.
    pub(crate) fn open_avatar_creator(&mut self) {
        self.editors.generator.open();
        if let Some(r) = &mut self.win {
            r.ui_dirty = true;
        }
    }

    /// A menu change while an editor is open (`Intent::LeaveEditor`): the editor decides (clean
    /// leaves at once, dirty asks), and the change is applied when it answers `Close`.
    pub(crate) fn editor_leave_for_menu(&mut self, target: Popover) {
        match &mut self.editors.editor {
            Some(e) => {
                self.editors.after_leave = Some(target);
                e.request_leave(Leave::Close);
            }
            None => {
                let m = self.menus.apply_menu(target);
                self.run_menu_intents(m);
            }
        }
    }

    fn close_editor(&mut self) {
        if let Some(e) = self.editors.editor.take() {
            self.editors.carry = e.carry();
        }
        self.menus.editor_open = false;
        if let Some(t) = self.editors.after_leave.take() {
            let m = self.menus.apply_menu(t);
            self.run_menu_intents(m);
        }
    }

    /// The server answered a save the editor waits for.
    pub(crate) fn on_editor_answer(&mut self, a: EditorAnswer) {
        let EditorAnswer::Saved(r) = a;
        if let Some(e) = &mut self.editors.editor {
            e.save_finished(r);
        }
        if let Some(r) = &mut self.win {
            r.ui_dirty = true;
        }
    }

    fn spawn_save(
        &mut self,
        quiet: bool,
        call: impl FnOnce(
            pa_net::Http,
        )
            -> futures_util::future::BoxFuture<'static, Result<(), pa_net::NetError>>
        + Send
        + 'static,
    ) {
        let Some(http) = self.http() else {
            if !quiet {
                self.on_editor_answer(EditorAnswer::Saved(Err(
                    "could not reach the server".to_owned()
                )));
            }
            return;
        };
        let out = self.out.clone();
        self.rt.spawn(async move {
            let r = call(http).await;
            let text = r.map_err(|e| crate::exec::net_text(&out, &e, None));
            if quiet {
                if let Err(e) = text {
                    tracing::warn!("a quiet save failed: {e}");
                }
            } else {
                out.post(AppEvent::Answer(Answer::Editor(EditorAnswer::Saved(text))));
            }
        });
    }

    /// Executes what the editors asked for.
    pub(crate) fn run_editor_intents(&mut self, intents: Intents) {
        for i in intents {
            match i {
                Intent::Kit(k) => self.run_kit(k),
                Intent::Send(m) => self.send(m),
                Intent::SaveAvatar { png, header, quiet } => {
                    self.spawn_save(quiet, move |http| {
                        Box::pin(async move {
                            pa_net::routes::art::save_avatar(&http, png, &header).await
                        })
                    });
                }
                Intent::SaveAsset {
                    asset_type,
                    name,
                    png,
                    header,
                    quiet,
                } => {
                    self.spawn_save(quiet, move |http| {
                        Box::pin(async move {
                            pa_net::routes::art::save_asset(&http, &asset_type, &name, png, &header)
                                .await
                        })
                    });
                }
                Intent::Export {
                    stem,
                    png,
                    manifest,
                } => self.export_character(&stem, &png, manifest.as_deref()),
                Intent::PickFiles(p) => self.pick_editor_files(p),
                Intent::OpenEditor { category, template } => {
                    self.open_editor(category, template, true);
                }
                Intent::OpenGenerator => self.open_avatar_creator(),
                Intent::EditAvatar => self.open_avatar_editor(),
                Intent::EditPixels { composed } => {
                    let id = self
                        .win
                        .as_ref()
                        .and_then(|r| r.engine.world.scene.view().my_avatar_id.clone())
                        .unwrap_or_default();
                    self.editors.generator.close();
                    self.editors.editor = Some(Editor::open_composed(&id, &composed));
                    self.menus.editor_open = true;
                    self.editors.back_to_assets = false;
                }
                Intent::Back => {
                    let to_assets = self.editors.back_to_assets;
                    self.close_editor();
                    if to_assets {
                        self.menus.open = Popover::Assets;
                    } else {
                        let m = self.menus.apply_menu(Popover::Settings);
                        self.run_menu_intents(m);
                    }
                }
                Intent::Close => self.close_editor(),
            }
        }
        if let Some(r) = &mut self.win {
            r.ui_dirty = true;
        }
    }

    fn export_character(&mut self, stem: &str, png: &[u8], manifest: Option<&str>) {
        let Some(path) = self
            .platform
            .files
            .save("Export character", &format!("{stem}.png"))
        else {
            return;
        };
        let path = path.with_extension("png");
        let mut result = std::fs::write(&path, png);
        if result.is_ok()
            && let Some(m) = manifest
        {
            result = std::fs::write(path.with_extension("json"), m);
        }
        match result {
            Ok(()) => self.say_status(&format!("Exported {}", path.display())),
            Err(e) => self.say_status(&format!("Export failed: {e}")),
        }
    }

    /// The picker of the import buttons. The platform dialog picks one file, so a character import
    /// picks the `.png` and takes the `.json` that sits beside it with the same stem (DEV-APP-21).
    fn pick_editor_files(&mut self, purpose: PickPurpose) {
        let filters: &[(&str, &[&str])] = match purpose {
            PickPurpose::ImportCharacter => &[("Character sheet", &["png"])],
            PickPurpose::ImportFrames => {
                &[("Images", &["png", "jpg", "jpeg", "webp", "gif", "bmp"])]
            }
        };
        let Some(path) = self.platform.files.open("Choose a file", filters) else {
            return;
        };
        let mut files = Vec::new();
        let mut paths = vec![path.clone()];
        if purpose == PickPurpose::ImportCharacter {
            let side = path.with_extension("json");
            if side.is_file() {
                paths.push(side);
            }
        }
        for p in paths {
            // A character sheet is at most a few megabytes; a bigger file is not one.
            match std::fs::metadata(&p) {
                Ok(m) if m.len() <= 8 * 1024 * 1024 => {}
                _ => continue,
            }
            if let Ok(bytes) = std::fs::read(&p) {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let mime = match p.extension().and_then(|e| e.to_str()) {
                    Some("png") => "image/png",
                    Some("json") => "application/json",
                    _ => "",
                };
                files.push(PickedFile {
                    name,
                    mime: mime.to_owned(),
                    bytes,
                });
            }
        }
        if let Some(e) = &mut self.editors.editor {
            e.files_picked(purpose, files);
        }
    }
}
