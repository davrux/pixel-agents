//! The editor window (EDITORS-30..49, 74): the egui view over [`EditSession`].
//!
//! `CharacterEditor.ts` is one DOM panel; here it is an egui `Area` anchored where `#pa-chars` is
//! (top right), a second one on the left for the frame importer (`#pa-c-import`), and the dialogs
//! it raises on the kit's modal stack. The view is pure: it reads the session and the catalog,
//! changes the session through its methods, and returns [`Intent`]s; the network, the file
//! dialogs and the clipboard belong to pa-app.

use std::time::Duration;

use egui::{
    Align, Align2, Area, Color32, Context, Frame as EFrame, Id, Layout, Margin, Order, Pos2, Rect,
    Sense, Shape, Stroke, StrokeKind, Ui, vec2,
};
use pa_kit::dialogs::{self, DialogResult, Outcome};
use pa_kit::tokens::*;
use pa_kit::{
    ButtonKind, ModalStack, TextField, TextHost, btn, chip_on, house_label, house_paragraph,
    house_title,
};
use pa_media::RgbaImage;
use pa_shared::spec::PetBehaviors;
use pa_text::RichText;

use crate::catalog::Catalog;
use crate::gfx::{Textures, checker, paint_frame, thumb_box};
use crate::import::{
    ImportGrid, ImportPlan, PickedFile, apply_import, confirm_message, import_cell, plan_import,
};
use crate::look::{self, BtnSpec};
use crate::model::{
    Carry, Dir, EditSession, MAX_TRACK_FRAMES, Tool, new_char_id, pet_relation_labels, skin_label,
    spec_slots,
};
use crate::sprite::{Frame, rect_from_corners};
use crate::{Category, Intent, Leave, PickPurpose};

const PANEL_WIDTH: f32 = 26.0 * REM;
const STATUS_GREEN: Color32 = LIVE;
/// How long a status line stays fully visible, then how long it fades (seconds).
const STATUS_HOLD: f64 = 1.6;
const STATUS_FADE: f64 = 0.4;
/// The reload after a save when no asset message announced the new art (the TS timer).
const RELOAD_AFTER: f64 = 0.25;
const SELECT_RED: Color32 = PRIMARY_TOP;
/// The inner width of the edit view: the panel's 480 px less the 10 px its scroll bar takes.
const EDIT_CONTENT_W: f32 = 470.0;
/// The tools line: as tall as its tallest button.
const TOOLS_LINE_H: f32 = 49.0;
/// A track row that has its `−` and `+`.
const TRACK_ROW_H: f32 = 38.0;
/// The inner width of the importer: 30 rem less its 2 rem of padding.
const IMPORT_CONTENT_W: f32 = 560.0;
/// `#pa-c-pose`: 1 rem, padding 0.4 by 0.6 rem, 42 px tall, the browser's own arrow.
const POSE_SELECT: pa_kit::SelectLook = pa_kit::SelectLook {
    height: 42.0,
    pad_x: 12.0,
    radius: 0.35 * REM,
    bottom_bevel: true,
    font: 20.0,
    chevron: true,
};

/// What a dialog's answer does.
enum Follow {
    /// Leave the editor (`Discard unsaved changes?`).
    Leave(Leave),
    /// Replace the work copy with an imported sheet.
    Import(Box<ImportPlan>),
    /// Delete a custom skin from the gallery.
    Delete { kind: &'static str, id: String },
}

/// Which view the editor shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    /// The gallery of the category (`pa-c-gallery`; only without a host Back).
    Gallery,
    /// One entity.
    Edit,
}

/// The editor window.
pub struct Editor {
    /// The session being edited.
    pub session: EditSession,
    view: View,
    status: Option<(String, f64)>,
    pending_status: Option<String>,
    tex: Option<Textures>,
    modals: ModalStack,
    dialogs: Vec<(Outcome, Follow)>,
    // text buffers of the inputs
    name_buf: String,
    w_buf: String,
    h_buf: String,
    min_buf: String,
    max_buf: String,
    conc_buf: String,
    // pointer state of the paint canvas
    painting: bool,
    sel_start: Option<(i32, i32)>,
    // preview
    seen_restarts: u32,
    preview_t0: f64,
    // after a save
    save_in_flight: bool,
    reload_at: Option<f64>,
    reload_requested: bool,
    // import frames
    import_open: bool,
    import_img: Option<RgbaImage>,
    grid: ImportGrid,
    grid_bufs: [String; 6],
    hover: Option<(i32, i32)>,
    // gallery
    new_dialog: bool,
    leave_now: Option<Leave>,
    /// Scroll the edit view to this offset on the next frame (the pictures of its lower half).
    scroll_to: Option<(f32, u8)>,
    /// How far the edit view could scroll when it was last drawn.
    scroll_max: f32,
}

impl Editor {
    /// Opens a category on one template (`editEntity`), or on a new blank entity when `template`
    /// is `None` (`newEntity`, the Assets panel's `＋ New avatar`). `None` is returned when the
    /// template is not there (the TS calls `onBack`).
    pub fn open(category: Category, template: Option<&str>, cat: &Catalog) -> Option<Editor> {
        Editor::open_with(category, template, cat, &Carry::default())
    }

    /// [`Editor::open`] with what a previous session left (`W`, `H`, frame, direction, pose).
    pub fn open_with(
        category: Category,
        template: Option<&str>,
        cat: &Catalog,
        carry: &Carry,
    ) -> Option<Editor> {
        let session = match template {
            Some(id) => {
                let t = cat.template(id)?;
                EditSession::from_template(category, &t, carry)
            }
            None => {
                let ids = cat.category_ids(category);
                EditSession::blank(category, &new_char_id(&ids), carry)
            }
        };
        Some(Editor::from_session(session, View::Edit))
    }

    /// Opens on a copy of a template under the next free id (`createNew(srcIndex)`).
    pub fn open_copy(category: Category, src: &str, cat: &Catalog) -> Option<Editor> {
        let t = cat.template(src)?;
        let ids = cat.category_ids(category);
        let session = EditSession::copy_of(category, &new_char_id(&ids), &t, &Carry::default());
        Some(Editor::from_session(session, View::Edit))
    }

    /// Opens the avatar editor on pixels the generator just composed (the fix of `Edit pixels`,
    /// DEV-ED-3): the data itself, not whatever sheet happened to be registered for the id.
    pub fn open_composed(my_id: &str, composed: &crate::generator::Composed) -> Editor {
        let t = crate::model::Template {
            id: my_id.to_owned(),
            name: Some(crate::generator::AVATAR_NAME.to_owned()),
            spec: Some(composed.spec.clone()),
            pet_config: None,
            work: composed.work.clone(),
        };
        let s = EditSession::from_template(Category::Avatar, &t, &Carry::default());
        let mut e = Editor::from_session(s, View::Edit);
        // The composed art is not yet on the server: it is unsaved until it is.
        e.session.dirty = false;
        e
    }

    /// Opens the gallery of a category (EDITORS-31): reachable only when the host has no Back.
    pub fn open_gallery(category: Category, cat: &Catalog) -> Editor {
        let ids = cat.category_ids(category);
        let session = match ids.first().and_then(|id| cat.template(id)) {
            Some(t) => EditSession::from_template(category, &t, &Carry::default()),
            None => EditSession::blank(category, &new_char_id(&ids), &Carry::default()),
        };
        Editor::from_session(session, View::Gallery)
    }

    fn from_session(session: EditSession, view: View) -> Editor {
        Editor {
            session,
            view,
            status: None,
            pending_status: None,
            tex: None,
            modals: ModalStack::default(),
            dialogs: Vec::new(),
            name_buf: String::new(),
            w_buf: String::new(),
            h_buf: String::new(),
            min_buf: String::new(),
            max_buf: String::new(),
            conc_buf: String::new(),
            painting: false,
            sel_start: None,
            seen_restarts: u32::MAX,
            preview_t0: 0.0,
            save_in_flight: false,
            reload_at: None,
            reload_requested: false,
            import_open: false,
            import_img: None,
            grid: ImportGrid::default(),
            grid_bufs: Default::default(),
            hover: None,
            new_dialog: false,
            leave_now: None,
            scroll_to: None,
            scroll_max: 0.0,
        }
    }

    /// What this session leaves for the next one.
    pub fn carry(&self) -> Carry {
        self.session.carry()
    }

    /// The status line, if one is up.
    pub fn status_text(&self) -> Option<&str> {
        self.status.as_ref().map(|(t, _)| t.as_str())
    }

    /// Whether any dialog of the editor is open.
    pub fn dialog_open(&self) -> bool {
        self.modals.is_open()
    }

    /// Whether the import-frames panel is showing.
    pub fn import_panel_open(&self) -> bool {
        self.import_open
    }

    /// Scrolls the edit view to `y` px from its top on the next frame.
    pub fn scroll_to(&mut self, y: f32) {
        self.scroll_to = Some((y, 2));
    }

    /// Opens the frame importer, as `⇪ Import frames…` does (the pictures of the importer need it
    /// open without a click).
    pub fn open_import_panel(&mut self) {
        self.import_open = true;
    }

    /// The host wants to leave (Back, a menu change, a press on the world: EDITORS-74): a clean
    /// session leaves at once, a dirty one asks `Discard unsaved changes?` first. The answer
    /// arrives as [`Intent::Back`] or [`Intent::Close`] from a later `show`.
    pub fn request_leave(&mut self, then: Leave) {
        if self.view != View::Edit || !self.session.dirty {
            self.leave_now = Some(then);
            return;
        }
        if self
            .dialogs
            .iter()
            .any(|(_, f)| matches!(f, Follow::Leave(_)))
        {
            return; // the question is already up
        }
        let out = dialogs::outcome();
        let modal = dialogs::confirm(
            "Discard unsaved changes?",
            "Discard unsaved changes?",
            "Discard",
            true,
            out.clone(),
        );
        self.modals.push(modal);
        self.dialogs.push((out, Follow::Leave(then)));
    }

    /// The server answered a save (`SaveAvatar`/`SaveAsset` with `quiet: false`).
    pub fn save_finished(&mut self, result: Result<(), String>) {
        self.save_in_flight = false;
        match result {
            Ok(()) => {
                let text = self.session.saved_ok();
                self.pending_status = Some(text);
                self.reload_requested = true;
                self.reload_at = None;
            }
            Err(e) => self.pending_status = Some(format!("Not saved: {e}")),
        }
    }

    /// The asset messages changed what the templates say: if a save is waiting for its art, the
    /// editor reloads now instead of at the 250 ms fallback (editors.md 4.2 item 2).
    pub fn assets_changed(&mut self, cat: &Catalog) {
        if self.reload_requested {
            self.reload(cat);
        }
    }

    fn reload(&mut self, cat: &Catalog) {
        self.reload_requested = false;
        self.reload_at = None;
        // DEV-ED-7: edits made since the save are not thrown away by the reload (the TS timer
        // replaced the work copy whatever had happened in the meantime).
        if self.session.dirty {
            return;
        }
        if let Some(t) = cat.template(&self.session.id) {
            self.session.reload_from(&t);
        }
    }

    /// Files the shell picked for a [`Intent::PickFiles`].
    pub fn files_picked(&mut self, purpose: PickPurpose, files: Vec<PickedFile>) {
        match purpose {
            PickPurpose::ImportCharacter => match plan_import(&self.session, &files) {
                Err(e) => self.pending_status = Some(e),
                Ok(plan) => {
                    let msg = confirm_message(&self.session, &plan);
                    let out = dialogs::outcome();
                    let modal =
                        dialogs::confirm("Import character", &msg, "Replace", true, out.clone());
                    self.modals.push(modal);
                    self.dialogs.push((out, Follow::Import(Box::new(plan))));
                }
            },
            PickPurpose::ImportFrames => {
                let Some(f) = files.into_iter().next() else {
                    return;
                };
                match decode_picked_image(&f.bytes) {
                    Ok(img) => {
                        self.grid =
                            ImportGrid::after_load(self.session.w, self.session.h, img.width);
                        self.sync_grid_bufs();
                        self.hover = None;
                        self.import_img = Some(img);
                    }
                    // a failed decode keeps whatever was loaded before
                    Err(_) => self.pending_status = Some("Could not load image".to_owned()),
                }
            }
        }
    }

    fn sync_grid_bufs(&mut self) {
        let g = self.grid;
        self.grid_bufs = [g.cw, g.ch, g.ox, g.oy, g.gx, g.gy].map(|v| v.to_string());
    }

    fn say(&mut self, text: impl Into<String>) {
        self.pending_status = Some(text.into());
    }

    // ---- the frame ----------------------------------------------------------------------------

    /// Draws the editor; returns what it wants done.
    pub fn show(&mut self, ctx: &Context, cat: &Catalog) -> Vec<Intent> {
        let now = ctx.input(|i| i.time);
        let tex = Textures::of(ctx);
        self.tex = Some(tex.clone());
        let mut out: Vec<Intent> = Vec::new();
        if let Some(t) = self.pending_status.take() {
            self.status = Some((t, now));
        }
        if self.reload_requested && self.reload_at.is_none() {
            self.reload_at = Some(now + RELOAD_AFTER);
        }
        if let Some(at) = self.reload_at {
            if now >= at {
                self.reload(cat);
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(at - now));
            }
        }
        if let Some(then) = self.leave_now.take() {
            out.push(match then {
                Leave::Back => Intent::Back,
                Leave::Close => Intent::Close,
            });
            return out;
        }
        match self.view {
            View::Edit => self.show_edit(ctx, &tex, cat, now, &mut out),
            View::Gallery => self.show_gallery(ctx, &tex, cat, &mut out),
        }
        if self.import_open && self.view == View::Edit {
            self.show_import(ctx, &tex, &mut out);
        }
        let mut kit = Vec::new();
        self.modals.show(ctx, &mut kit);
        out.extend(kit.into_iter().map(Intent::Kit));
        self.poll_dialogs(cat, &mut out);
        // the status fades by itself
        if let Some((_, at)) = &self.status {
            let age = now - at;
            if age > STATUS_HOLD + STATUS_FADE {
                self.status = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        out
    }

    fn poll_dialogs(&mut self, cat: &Catalog, out: &mut Vec<Intent>) {
        let mut i = 0;
        while i < self.dialogs.len() {
            let answer = self.dialogs[i]
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            let Some(answer) = answer else {
                i += 1;
                continue;
            };
            let (_, follow) = self.dialogs.remove(i);
            if !matches!(answer, DialogResult::Ok(_)) {
                continue;
            }
            match follow {
                Follow::Leave(then) => self.leave_now = Some(then),
                Follow::Import(plan) => {
                    let text = apply_import(&mut self.session, &plan);
                    self.say(text);
                }
                Follow::Delete { kind, id } => {
                    out.push(Intent::Send(pa_net::ClientMsg::DeleteAsset {
                        asset_type: kind.to_owned(),
                        name: id,
                    }));
                    self.reload_requested = false;
                    let _ = cat;
                }
            }
        }
    }

    // ---- panel chrome -------------------------------------------------------------------------

    fn panel_frame() -> EFrame {
        EFrame::new()
            .fill(SURFACE)
            .stroke(Stroke::new(BORDER_WIDTH, BORDER))
            .corner_radius(PANEL_RADIUS)
            .inner_margin(Margin::same(18))
            .shadow(egui::Shadow {
                offset: [0, 12],
                blur: 28,
                spread: 0,
                color: Color32::from_black_alpha(140),
            })
    }

    fn area(
        ctx: &Context,
        id: &'static str,
        anchor: Align2,
        offset: egui::Vec2,
        body: impl FnOnce(&mut Ui),
    ) {
        Area::new(Id::unique(id))
            .order(Order::Foreground)
            .anchor(anchor, offset)
            .show(ctx, |ui| {
                ui.set_width(PANEL_WIDTH);
                Self::panel_frame().show(ui, |ui| {
                    ui.set_width(PANEL_WIDTH - 36.0 - 2.0 * BORDER_WIDTH);
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    body(ui);
                });
            });
    }

    fn label(ui: &mut Ui, text: &str) {
        // `#pa-chars .sizelabel`: the row's own 1 rem in the muted colour.
        house_label(ui, text, 20.0, MUTED);
    }

    /// A row at least `h` tall, whatever is first in it: egui centres a row's items against the
    /// height it starts with, and a label that comes before a taller field would sit above it.
    fn row<R>(ui: &mut Ui, h: f32, wrapped: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = h;
            if wrapped {
                ui.horizontal_wrapped(add).inner
            } else {
                ui.horizontal(add).inner
            }
        })
        .inner
    }

    /// The width of a one-line text at `size`, for laying out a box around it.
    fn text_width(ui: &Ui, text: &str, size: f32) -> f32 {
        let host = TextHost::of(ui.ctx());
        host.layout(
            ui.ctx(),
            &RichText::plain(text),
            size,
            size.round(),
            TEXT,
            None,
            pa_text::Align::Start,
        )
        .size()
        .0
        .ceil()
    }

    // ---- the edit view ------------------------------------------------------------------------

    fn show_edit(
        &mut self,
        ctx: &Context,
        tex: &Textures,
        cat: &Catalog,
        now: f64,
        out: &mut Vec<Intent>,
    ) {
        let _ = cat;
        // preview clock
        if self.session.preview_restarts != self.seen_restarts {
            self.seen_restarts = self.session.preview_restarts;
            self.preview_t0 = now;
        }
        let max_h = (ctx.viewport_rect().height() - 94.0).max(200.0);
        let mut acts: Vec<Act> = Vec::new();
        Area::new(Id::unique("pa-editor/panel"))
            .order(Order::Foreground)
            .anchor(Align2::RIGHT_TOP, vec2(-15.0, 74.0))
            .show(ctx, |ui| {
                ui.set_width(PANEL_WIDTH);
                // the bar is the 10 px the original's takes, flush against the border
                {
                    let sc = &mut ui.spacing_mut().scroll;
                    sc.bar_width = 10.0;
                    sc.bar_inner_margin = 0.0;
                    sc.bar_outer_margin = 0.0;
                }
                // `#pa-chars` scrolls ITSELF: the padding is inside what scrolls and the bar sits
                // between the border and the padding, so the frame has none of its own.
                Self::panel_frame()
                    .inner_margin(Margin::ZERO)
                    .show(ui, |ui| {
                        let mut area = egui::ScrollArea::vertical();
                        // a clamp against the first frames' content (text not yet shaped) would stop short
                        if let Some((y, wait)) = self.scroll_to.take() {
                            if wait == 0 {
                                // never past the end: egui springs an overshoot back for a second
                                area = area.vertical_scroll_offset(y.min(self.scroll_max));
                            } else {
                                self.scroll_to = Some((y, wait - 1));
                            }
                        }
                        let shown = area
                            .max_height(max_h - 2.0 * BORDER_WIDTH)
                            .min_scrolled_height(max_h - 2.0 * BORDER_WIDTH)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                EFrame::new().inner_margin(Margin::same(18)).show(ui, |ui| {
                                    ui.set_width(EDIT_CONTENT_W);
                                    let s = ui.spacing_mut();
                                    // `.row{gap:0.5rem;margin:0.5rem 0}`: one 10 px gap everywhere.
                                    s.item_spacing = vec2(10.0, 10.0);
                                    s.interact_size.y = 1.0;
                                    // the first row's own top margin
                                    ui.add_space(10.0);
                                    self.edit_body(ui, ctx, tex, now, &mut acts);
                                });
                            });
                        self.scroll_max =
                            (shown.content_size.y - shown.inner_rect.height()).max(0.0);
                    });
            });
        for a in acts {
            self.apply(a, ctx, out);
        }
    }

    fn sync_buffers(&mut self, ctx: &Context) {
        let focused = |id: &str| ctx.memory(|m| m.has_focus(Id::unique(id)));
        let s = &self.session;
        if !focused("pa-editor/name") {
            self.name_buf = s.name.clone().unwrap_or_default();
        }
        if !focused("pa-editor/w") {
            self.w_buf = s.w.to_string();
        }
        if !focused("pa-editor/h") {
            self.h_buf = s.h.to_string();
        }
        if let Some(c) = s.pet_config {
            if !focused("pa-editor/min") {
                self.min_buf = c.min_sec.to_string();
            }
            if !focused("pa-editor/max") {
                self.max_buf = c.max_sec.to_string();
            }
            if !focused("pa-editor/conc") {
                self.conc_buf = c.max_concurrent.to_string();
            }
        }
    }

    fn field(
        ui: &mut Ui,
        id: &'static str,
        label: &str,
        buf: &mut String,
        width: f32,
        max: Option<usize>,
        look: pa_kit::FieldLook,
    ) -> egui::Response {
        let f = TextField {
            placeholder: String::new(),
            max_utf16: max,
            password: false,
            label: label.to_owned(),
        };
        // The field sizes itself from its look, not from the row it stands in. (No scope: a nested
        // `Ui` cannot break a wrapping row.)
        let row_min = ui.spacing().interact_size.y;
        ui.spacing_mut().interact_size.y = 1.0;
        let r = f
            .show_look(
                ui,
                buf,
                pa_kit::FieldLayout {
                    id: Some(Id::unique(id)),
                    width: Some(width),
                },
                look,
            )
            .0;
        ui.spacing_mut().interact_size.y = row_min;
        r
    }

    fn edit_body(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        tex: &Textures,
        now: f64,
        acts: &mut Vec<Act>,
    ) {
        self.sync_buffers(ctx);
        let cfg = self.session.cfg();
        // 1. Back and the name
        ui.horizontal(|ui| {
            if look::button(ui, "← Back", BtnSpec::BIG, false, None).clicked() {
                acts.push(Act::Leave(Leave::Back));
            }
            if !cfg.derived_name {
                let w = ui.available_width();
                let r = Self::field(
                    ui,
                    "pa-editor/name",
                    "Name",
                    &mut self.name_buf,
                    w,
                    Some(32),
                    look::NAME_FIELD,
                );
                if r.changed() {
                    let clean = self.session.set_name(&self.name_buf);
                    if clean != self.name_buf {
                        self.name_buf = clean;
                    }
                }
                if self.name_buf.is_empty() {
                    ui.ctx()
                        .accesskit_node_builder(Id::unique("pa-editor/name"), |n| {
                            n.set_description("char name")
                        });
                }
            }
        });
        // 2. Size
        Self::row(ui, 35.0, false, |ui| {
            Self::label(ui, "Size");
            let rw = Self::field(
                ui,
                "pa-editor/w",
                "Width",
                &mut self.w_buf,
                84.0,
                Some(2),
                look::NUMBER_FIELD,
            );
            Self::label(ui, "×");
            let rh = Self::field(
                ui,
                "pa-editor/h",
                "Height",
                &mut self.h_buf,
                84.0,
                Some(2),
                look::NUMBER_FIELD,
            );
            house_label(ui, "px · max 64×64", 16.0, MUTED);
            if rw.lost_focus() || rh.lost_focus() {
                acts.push(Act::Size(self.w_buf.clone(), self.h_buf.clone()));
            }
        });
        // 3. Pet config
        if let Some(c) = self.session.pet_config {
            ui.push_id("petrows", |ui| self.pet_rows(ui, c, acts));
        }
        // 4. Directions
        ui.horizontal_wrapped(|ui| {
            for d in Dir::ALL {
                if look::button(ui, d.label(), BtnSpec::TAB, self.session.dir == d, None).clicked()
                {
                    acts.push(Act::Dir(d));
                }
            }
        });
        // 5. Preview and pose
        ui.push_id("preview", |ui| self.preview_row(ui, ctx, tex, now, acts));
        // 6. Frame strip
        ui.push_id("strip", |ui| self.strip(ui, tex, acts));
        // 7. Tools
        self.tools(ui, acts);
        // 8. Paint canvas
        self.canvas(ui, ctx, tex, acts);
        // 9. Tracks
        ui.push_id("tracks", |ui| self.tracks(ui, acts));
        if look::button(ui, "Clear current frame", BtnSpec::BIG, false, None).clicked() {
            acts.push(Act::Clear);
        }
        ui.horizontal_wrapped(|ui| {
            if look::button(ui, "⇪ Import frames…", BtnSpec::BIG, false, None)
                .on_hover_text("Pick individual frames out of a PNG sprite sheet")
                .clicked()
            {
                acts.push(Act::ToggleImport);
            }
            if look::button(ui, "⇩ Import character…", BtnSpec::BIG, false, None)
                .on_hover_text("Replace this character from an Export: select the .png and its .json manifest together")
                .clicked()
            {
                acts.push(Act::Pick(PickPurpose::ImportCharacter));
            }
        });
        // status (its own id scope: a line that comes and goes must not shift the ids below it);
        // a row of its own, 18 px tall, with no margin
        ui.push_id("status", |ui| {
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 18.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    // the row keeps its height while the line is empty
                    ui.set_min_height(18.0);
                    if let Some((text, at)) = &self.status {
                        let age = now - at;
                        let alpha = if age <= STATUS_HOLD {
                            1.0
                        } else {
                            (1.0 - (age - STATUS_HOLD) / STATUS_FADE).clamp(0.0, 1.0)
                        };
                        house_label(ui, text, 18.0, STATUS_GREEN.gamma_multiply(alpha as f32));
                    }
                },
            )
        });
        // foot: `margin-top:0.6rem` is taller than the 10 px of the row above
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 10.0) / 2.0;
            let can = self.session.can_save();
            ui.add_enabled_ui(can, |ui| {
                let r = look::button(ui, "Save", BtnSpec::FOOT, true, Some(w));
                let r = if can {
                    r
                } else {
                    r.on_disabled_hover_text(EditSession::SAVE_DISABLED_TIP)
                };
                if r.clicked() {
                    acts.push(Act::Save);
                }
            });
            if look::button(ui, "Export", BtnSpec::FOOT, false, Some(w))
                .on_hover_text("Download a PNG sheet to add to the repo")
                .clicked()
            {
                acts.push(Act::Export);
            }
        });
    }

    fn pet_rows(&mut self, ui: &mut Ui, c: pa_shared::spec::PetConfig, acts: &mut Vec<Act>) {
        let mut b = c.behaviors;
        let mut active = c.active;
        let mut changed = false;
        Self::row(ui, 35.0, false, |ui| {
            if look::tick_box(ui, &mut active, "Active", 20.0, MUTED).changed() {
                changed = true;
            }
            Self::label(ui, "every");
            let a = Self::field(
                ui,
                "pa-editor/min",
                "Minimum seconds",
                &mut self.min_buf,
                84.0,
                Some(4),
                look::NUMBER_FIELD,
            );
            Self::label(ui, "–");
            let m = Self::field(
                ui,
                "pa-editor/max",
                "Maximum seconds",
                &mut self.max_buf,
                84.0,
                Some(4),
                look::NUMBER_FIELD,
            );
            Self::label(ui, "s · max");
            let k = Self::field(
                ui,
                "pa-editor/conc",
                "Maximum concurrent",
                &mut self.conc_buf,
                84.0,
                Some(1),
                look::NUMBER_FIELD,
            );
            if a.lost_focus() || m.lost_focus() || k.lost_focus() {
                changed = true;
            }
        });
        let (chase, flee) = pet_relation_labels(self.session.pet_kind());
        // `Behavior` and its switches wrap like text: the break is decided here from the measured
        // widths, because egui cannot wrap a row from inside a nested ui.
        let mut switches: Vec<(String, bool)> = vec![
            ("Rest".to_owned(), b.rest),
            ("Feed & drink".to_owned(), b.feed_drink),
            ("Talk".to_owned(), b.talk),
        ];
        if let Some(l) = &chase {
            switches.push((l.clone(), b.chase));
        }
        if let Some(l) = &flee {
            switches.push((l.clone(), b.flee));
        }
        let max_w = EDIT_CONTENT_W;
        let mut x = Self::text_width(ui, "Behavior", 20.0);
        let mut lines: Vec<Vec<usize>> = vec![Vec::new()];
        for (i, (l, _)) in switches.iter().enumerate() {
            let w = look::tick_lead(20.0) + Self::text_width(ui, l, 20.0);
            let first = lines.last().is_some_and(Vec::is_empty);
            if !first && x + 10.0 + w > max_w {
                lines.push(Vec::new());
                x = w;
            } else {
                x += 10.0 + w;
            }
            lines.last_mut().expect("one line").push(i);
        }
        ui.vertical(|ui| {
            for (n, line) in lines.iter().enumerate() {
                Self::row(ui, 20.0, false, |ui| {
                    if n == 0 {
                        Self::label(ui, "Behavior");
                    }
                    for &i in line {
                        let label = switches[i].0.clone();
                        if look::tick_box(ui, &mut switches[i].1, &label, 20.0, MUTED).changed() {
                            changed = true;
                        }
                    }
                });
            }
        });
        let mut it = switches.iter().map(|(_, v)| *v);
        (b.rest, b.feed_drink, b.talk) = (
            it.next().unwrap_or(false),
            it.next().unwrap_or(false),
            it.next().unwrap_or(false),
        );
        if chase.is_some() {
            b.chase = it.next().unwrap_or(false);
        }
        if flee.is_some() {
            b.flee = it.next().unwrap_or(false);
        }
        if changed {
            acts.push(Act::PetConfig {
                active,
                min: self.min_buf.clone(),
                max: self.max_buf.clone(),
                conc: self.conc_buf.clone(),
                behaviors: b,
            });
        }
    }

    fn preview_row(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        tex: &Textures,
        now: f64,
        acts: &mut Vec<Act>,
    ) {
        let options = self.session.pose_options();
        ui.horizontal(|ui| {
            // `.prevbox`: the canvas is 5 rem high and as wide as its frame (at least 3 rem), with
            // 0.2 rem of padding and the 2 px border around it, glued to the bottom and centred.
            let (w, hh) = (self.session.w as f32, self.session.h as f32);
            let canvas = vec2((5.0 * REM * w / hh.max(1.0)).max(3.0 * REM), 5.0 * REM);
            let pad = 0.2 * REM + BORDER_WIDTH;
            let (rect, _) =
                ui.allocate_exact_size(canvas + vec2(2.0 * pad, 2.0 * pad), Sense::hover());
            let padding_box = rect.shrink(BORDER_WIDTH);
            checker(ui.painter(), padding_box, padding_box.min, 0.3 * REM);
            ui.painter().rect_stroke(
                rect,
                0.35 * REM,
                Stroke::new(BORDER_WIDTH, BORDER),
                StrokeKind::Inside,
            );
            let seq = self.session.pose_frames(&self.session.preview_pose);
            let ms = self.session.preview_frame_ms(&self.session.preview_pose);
            let animating = ms > 0 && seq.len() > 1;
            let idx = if animating {
                (((now - self.preview_t0) * 1000.0) / f64::from(ms))
                    .floor()
                    .max(0.0) as usize
            } else {
                0
            };
            let n = self.session.frames_in(self.session.dir);
            let pick = seq[idx % seq.len()];
            let frame = self.session.dir_frame(self.session.dir, pick).or_else(|| {
                n.checked_sub(1)
                    .and_then(|l| self.session.dir_frame(self.session.dir, l))
            });
            if let Some(f) = frame {
                let content = rect.shrink(pad);
                let size = vec2(5.0 * REM * w / hh.max(1.0), 5.0 * REM);
                let r = Rect::from_center_size(
                    Pos2::new(content.center().x, content.bottom() - size.y / 2.0),
                    size,
                );
                paint_frame(ui, tex, &f, r, Color32::WHITE);
            }
            if animating {
                let into = ((now - self.preview_t0) * 1000.0) % f64::from(ms);
                ctx.request_repaint_after(Duration::from_millis(
                    (f64::from(ms) - into).max(1.0) as u64
                ));
            }
            Self::label(ui, "Preview");
            // `<select id=pa-c-pose>`: as wide as its longest option plus the box and the arrow.
            let current = options
                .iter()
                .find(|(n, _)| *n == self.session.preview_pose)
                .map_or("", |(_, l)| l.as_str())
                .to_owned();
            let widest = options
                .iter()
                .map(|(_, l)| Self::text_width(ui, l, 20.0))
                .fold(0.0, f32::max);
            let pose = pa_kit::select(
                ui,
                "pa-editor/pose",
                &current,
                widest + 40.0,
                POSE_SELECT,
                |ui| {
                    for (name, label) in &options {
                        if pa_kit::select_item(ui, *name == self.session.preview_pose, label) {
                            acts.push(Act::Pose(name.clone()));
                        }
                    }
                },
            );
            // `title="Animation shown in the preview"`
            ui.ctx()
                .accesskit_node_builder(pose.id, |n| n.set_label("Animation shown in the preview"));
            house_label(ui, "· current direction", 16.0, MUTED);
        });
    }

    fn strip(&mut self, ui: &mut Ui, tex: &Textures, acts: &mut Vec<Act>) {
        let s = &self.session;
        let sc = (56.0 / s.h.max(1) as f32).round().clamp(1.0, 3.0);
        let defs = s.cfg().tracks;
        ui.horizontal_wrapped(|ui| {
            // `.strip{gap:0.35rem}`, `.fr{gap:0.15rem}`, labels 0.75 rem
            ui.spacing_mut().item_spacing = vec2(0.35 * REM, 0.35 * REM);
            for i in 0..s.frames_in(s.dir) {
                let Some(f) = s.dir_frame(s.dir, i) else {
                    continue;
                };
                let label = crate::model::frame_label_for(&s.spec, i, defs);
                let size = vec2(s.w as f32 * sc, s.h as f32 * sc) + vec2(4.0, 4.0);
                let col = Self::text_width(ui, &label, 15.0).max(size.x);
                ui.allocate_ui_with_layout(
                    vec2(col, size.y + 3.0 + 15.0),
                    Layout::top_down(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        let r = thumb_box(
                            ui,
                            tex,
                            &f,
                            vec2(s.w as f32 * sc, s.h as f32 * sc),
                            (i == s.frame).then_some(SELECT_RED),
                        );
                        if r.clicked() {
                            acts.push(Act::Frame(i));
                        }
                        house_label(ui, &label, 15.0, MUTED);
                    },
                );
            }
        });
    }

    /// `input[type=color]`: 2.6 by 2 rem with the 2 px border, the page behind it showing through
    /// the 2 by 4 px of padding, and the colour in a box of its own with a 1 px grey edge (the
    /// browser's swatch). A click opens the picker.
    fn color_swatch(ui: &mut Ui, color: [u8; 4], acts: &mut Vec<Act>) {
        const SWATCH_EDGE: Color32 = Color32::from_rgb(0x77, 0x77, 0x77);
        let (rect, resp) = ui.allocate_exact_size(vec2(2.6 * REM, 2.0 * REM), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Color"));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let current = Color32::from_rgb(color[0], color[1], color[2]);
        let p = ui.painter();
        p.rect_stroke(
            rect,
            0.0,
            Stroke::new(BORDER_WIDTH, BORDER),
            StrokeKind::Inside,
        );
        let swatch = rect.shrink2(vec2(BORDER_WIDTH + 2.0, BORDER_WIDTH + 4.0));
        p.rect(
            swatch,
            0.0,
            current,
            Stroke::new(1.0, SWATCH_EDGE),
            StrokeKind::Inside,
        );
        // The picker keeps its hue and saturation between frames: a grey would otherwise lose them
        // on the way through RGB.
        let key = resp.id.with("hsva");
        egui::Popup::from_toggle_button_response(&resp).show(|ui| {
            let mut hsva: egui::ecolor::Hsva = ui
                .data(|d| d.get_temp::<(Color32, egui::ecolor::Hsva)>(key))
                .filter(|(c, _)| *c == current)
                .map_or_else(|| egui::ecolor::Hsva::from(current), |(_, h)| h);
            if egui::color_picker::color_picker_hsva_2d(
                ui,
                &mut hsva,
                egui::color_picker::Alpha::Opaque,
            ) {
                let c = Color32::from(hsva);
                ui.data_mut(|d| d.insert_temp(key, (c, hsva)));
                acts.push(Act::Color([c.r(), c.g(), c.b()]));
            }
        });
    }

    fn tools(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        // One block of two lines: the tools, then `Onion` pushed to the right by `margin-left:auto`
        // onto a line of its own, because the first line has no room left for it.
        ui.vertical(|ui| {
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), TOOLS_LINE_H),
                Layout::left_to_right(Align::Center),
                |ui| {
                    Self::color_swatch(ui, self.session.color, acts);
                    for (tool, label, tip) in [
                        (Tool::Paint, "✏ Paint", ""),
                        (Tool::Erase, "⌫ Erase", ""),
                        (Tool::Pick, "⦿ Pick", ""),
                        (Tool::Select, "⬚", "Select a region to copy"),
                    ] {
                        let r =
                            look::button(ui, label, BtnSpec::TOOL, self.session.tool == tool, None);
                        let r = if tip.is_empty() {
                            r
                        } else {
                            r.on_hover_text(tip)
                        };
                        if r.clicked() {
                            acts.push(Act::Tool(tool));
                        }
                    }
                    if look::button(ui, "⎘", BtnSpec::TOOL, false, None)
                        .on_hover_text("Paste the copied region here")
                        .clicked()
                    {
                        acts.push(Act::Paste);
                    }
                },
            );
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 19.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    let mut on = self.session.onion;
                    if look::tick_box(ui, &mut on, "Onion", 14.0, TEXT).changed() {
                        acts.push(Act::Onion);
                    }
                },
            );
        });
    }

    fn canvas(&mut self, ui: &mut Ui, ctx: &Context, tex: &Textures, acts: &mut Vec<Act>) {
        let s = &self.session;
        let cell = (340.0 / s.w.max(1) as f32)
            .floor()
            .min((460.0 / s.h.max(1) as f32).floor())
            .clamp(2.0, 13.0);
        let size = vec2(s.w as f32 * cell, s.h as f32 * cell);
        let (rect, resp) = ui.allocate_exact_size(size + vec2(4.0, 4.0), Sense::click_and_drag());
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Canvas,
                true,
                format!(
                    "Paint canvas: {} · {}",
                    s.dir.label(),
                    crate::model::frame_label_for(&s.spec, s.frame, s.cfg().tracks)
                ),
            )
        });
        let inner = rect.shrink(2.0);
        let painter = ui.painter();
        checker(painter, inner, inner.min, 10.0);
        painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(BORDER_WIDTH, BORDER),
            StrokeKind::Inside,
        );
        if s.onion
            && s.frame > 0
            && let Some(f) = s.dir_frame(s.dir, s.frame - 1)
        {
            paint_frame(ui, tex, &f, inner, Color32::from_white_alpha(64));
        }
        if let Some(f) = s.dir_frame(s.dir, s.frame) {
            paint_frame(ui, tex, &f, inner, Color32::WHITE);
        }
        let grid = Stroke::new(1.0, Color32::from_white_alpha(15));
        for x in 0..=s.w {
            let px = inner.left() + x as f32 * cell;
            painter.line_segment(
                [Pos2::new(px, inner.top()), Pos2::new(px, inner.bottom())],
                grid,
            );
        }
        for y in 0..=s.h {
            let py = inner.top() + y as f32 * cell;
            painter.line_segment(
                [Pos2::new(inner.left(), py), Pos2::new(inner.right(), py)],
                grid,
            );
        }
        if let Some(sel) = s.selection {
            let r = Rect::from_min_size(
                inner.min + vec2(sel.x as f32 * cell, sel.y as f32 * cell),
                vec2(sel.w as f32 * cell, sel.h as f32 * cell),
            );
            let pts = [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
                r.left_top(),
            ];
            painter.add(Shape::dashed_line(
                &pts,
                Stroke::new(2.0, Color32::from_rgb(0xff, 0xd3, 0x4d)),
                4.0,
                3.0,
            ));
        }
        // pointer: the primary button paints (DEV-ED-8: the TS let any button paint)
        let (pressed, down, pos) = ctx.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.latest_pos(),
            )
        });
        let at = |p: Pos2, clamp: bool| -> Option<(i32, i32)> {
            let x = ((p.x - inner.left()) / inner.width() * s.w as f32).floor() as i32;
            let y = ((p.y - inner.top()) / inner.height() * s.h as f32).floor() as i32;
            if clamp {
                Some((x.clamp(0, s.w as i32 - 1), y.clamp(0, s.h as i32 - 1)))
            } else if x < 0 || y < 0 || x >= s.w as i32 || y >= s.h as i32 {
                None
            } else {
                Some((x, y))
            }
        };
        if pressed && resp.hovered() {
            if let Some(p) = pos {
                if s.tool == Tool::Select {
                    let c = at(p, true).unwrap_or((0, 0));
                    acts.push(Act::SelectStart(c));
                } else {
                    acts.push(Act::PaintStart(at(p, false)));
                }
            }
        } else if down && (self.painting || self.sel_start.is_some()) {
            if let Some(p) = pos {
                if self.sel_start.is_some() {
                    acts.push(Act::SelectMove(at(p, true).unwrap_or((0, 0))));
                } else if s.tool != Tool::Pick {
                    acts.push(Act::PaintMove(at(p, false)));
                }
            }
        } else if !down && (self.painting || self.sel_start.is_some()) {
            acts.push(Act::PointerUp);
        }
    }

    fn tracks(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let s = &self.session;
        let defs = s.cfg().tracks;
        let slots = spec_slots(&s.spec, defs);
        // `#pa-c-tracks{gap:0.3rem}`; a row that carries the `−` is 38 px tall in the original (the
        // minus sign comes from a taller font), an `＋ … track` row 32 px.
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.3 * REM);
            for d in defs {
                match slots.iter().find(|sl| sl.name == d.name) {
                    None => {
                        if look::button(
                            ui,
                            &format!("＋ {} track", d.label),
                            BtnSpec::TRACK,
                            false,
                            None,
                        )
                        .clicked()
                        {
                            acts.push(Act::AddFrame(d.name));
                        }
                    }
                    Some(sl) => {
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), TRACK_ROW_H),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.allocate_ui_with_layout(
                                    vec2(5.0 * REM, 19.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.set_min_size(vec2(5.0 * REM, 19.0));
                                        house_label(
                                            ui,
                                            d.label,
                                            19.0,
                                            Color32::from_rgb(0xd7, 0xd9, 0xda),
                                        );
                                    },
                                );
                                ui.add_enabled_ui(sl.count > d.min as usize, |ui| {
                                    if look::button(ui, "−", BtnSpec::TRACK, false, None).clicked()
                                    {
                                        acts.push(Act::RemoveFrame(d.name));
                                    }
                                });
                                // `.tcount{min-width:1.6rem;text-align:center}`
                                ui.allocate_ui_with_layout(
                                    vec2(1.6 * REM, 19.0),
                                    Layout::top_down(Align::Center),
                                    |ui| {
                                        ui.set_min_size(vec2(1.6 * REM, 19.0));
                                        house_label(ui, &format!("{}f", sl.count), 19.0, MUTED);
                                    },
                                );
                                ui.add_enabled_ui(sl.count < MAX_TRACK_FRAMES as usize, |ui| {
                                    if look::button(ui, "+", BtnSpec::TRACK, false, None).clicked()
                                    {
                                        acts.push(Act::AddFrame(d.name));
                                    }
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let label = if sl.play == pa_shared::spec::Play::PingPong {
                                        "⇄ ping-pong"
                                    } else {
                                        "→ loop"
                                    };
                                    if look::button(ui, label, BtnSpec::TRACK, false, None)
                                        .on_hover_text("Toggle playback order")
                                        .clicked()
                                    {
                                        acts.push(Act::TogglePlay(d.name));
                                    }
                                });
                            },
                        );
                    }
                }
            }
        });
    }

    fn apply(&mut self, a: Act, ctx: &Context, out: &mut Vec<Intent>) {
        match a {
            Act::Leave(l) => self.request_leave(l),
            Act::Size(w, h) => match self.session.commit_size(&w, &h) {
                Ok(_) => {}
                Err(e) => self.say(e),
            },
            Act::Dir(d) => self.session.set_dir(d),
            Act::Pose(p) => self.session.set_preview_pose(&p),
            Act::Frame(i) => self.session.frame = i,
            Act::Tool(t) => self.session.tool = t,
            Act::Color(rgb) => {
                self.session.color = [rgb[0], rgb[1], rgb[2], 255];
                self.session.tool = Tool::Paint;
            }
            Act::Onion => self.session.onion = !self.session.onion,
            Act::Paste => {
                let t = self.session.paste();
                self.say(t);
            }
            Act::Clear => self.session.clear_current_frame(),
            Act::AddFrame(n) => {
                if let Err(e) = self.session.add_track_frame(n) {
                    self.say(e);
                }
            }
            Act::RemoveFrame(n) => {
                self.session.remove_track_frame(n);
            }
            Act::TogglePlay(n) => self.session.toggle_track_play(n),
            Act::PetConfig {
                active,
                min,
                max,
                conc,
                behaviors,
            } => {
                self.session
                    .apply_pet_config(active, &min, &max, &conc, behaviors);
            }
            Act::SelectStart(c) => {
                self.sel_start = Some(c);
                self.session.selection = Some(rect_from_corners(c.0, c.1, c.0, c.1));
            }
            Act::SelectMove(c) => {
                if let Some(s) = self.sel_start {
                    self.session.selection = Some(rect_from_corners(s.0, s.1, c.0, c.1));
                }
            }
            Act::PaintStart(c) => {
                self.painting = true;
                if let Some((x, y)) = c {
                    self.session.apply_tool(x, y);
                }
            }
            Act::PaintMove(c) => {
                if let Some((x, y)) = c {
                    self.session.apply_tool(x, y);
                }
            }
            Act::PointerUp => {
                if self.sel_start.take().is_some() {
                    if let Some(t) = self.session.copy_selection() {
                        self.say(t);
                    }
                } else {
                    self.painting = false;
                }
            }
            Act::ToggleImport => self.import_open = !self.import_open,
            Act::Pick(p) => out.push(Intent::PickFiles(p)),
            Act::Save => self.do_save(out),
            Act::Export => self.do_export(out),
        }
        ctx.request_repaint();
    }

    /// The Save button's action: the checks, the encode and the request (an empty list when a
    /// check refused, with the reason on the status line).
    pub fn request_save(&mut self) -> Vec<Intent> {
        let mut out = Vec::new();
        self.do_save(&mut out);
        out
    }

    /// The Export button's action.
    pub fn request_export(&mut self) -> Vec<Intent> {
        let mut out = Vec::new();
        self.do_export(&mut out);
        out
    }

    fn do_save(&mut self, out: &mut Vec<Intent>) {
        if let Err(e) = self.session.prepare_save() {
            self.say(e);
            return;
        }
        let png = match self.session.sheet_png() {
            Ok(p) => p,
            Err(e) => {
                self.say(e);
                return;
            }
        };
        let header = self.session.sheet_header();
        // no in-flight guard: the TS lets Save be pressed twice and posts twice
        self.save_in_flight = true;
        out.push(match self.session.category {
            Category::Avatar => Intent::SaveAvatar {
                png,
                header,
                quiet: false,
            },
            Category::Character => Intent::SaveAsset {
                asset_type: "character".into(),
                name: self.session.id.clone(),
                png,
                header,
                quiet: false,
            },
            Category::Pet => Intent::SaveAsset {
                asset_type: "pet".into(),
                name: self.session.id.clone(),
                png,
                header,
                quiet: false,
            },
        });
    }

    fn do_export(&mut self, out: &mut Vec<Intent>) {
        self.session.ensure_left();
        match self.session.sheet_png() {
            Ok(png) => {
                let manifest =
                    (!self.session.is_default_layout()).then(|| self.session.export_manifest());
                out.push(Intent::Export {
                    stem: self.session.export_stem(),
                    png,
                    manifest,
                });
                let t = self.session.export_status().to_owned();
                self.say(t);
            }
            Err(e) => self.say(e),
        }
    }

    // ---- import frames ------------------------------------------------------------------------

    fn show_import(&mut self, ctx: &Context, tex: &Textures, out: &mut Vec<Intent>) {
        let mut acts: Vec<ImpAct> = Vec::new();
        let target = {
            let s = &self.session;
            format!(
                "→ {} · {}",
                s.dir.label(),
                crate::model::frame_label_for(&s.spec, s.frame, s.cfg().tracks)
            )
        };
        let _ = tex;
        Area::new(Id::unique("pa-editor/import"))
            .order(Order::Foreground)
            .anchor(Align2::LEFT_TOP, vec2(10.0, 68.0))
            .show(ctx, |ui| {
                EFrame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(BORDER_WIDTH, BORDER))
                    .corner_radius(PANEL_RADIUS)
                    .inner_margin(Margin::same(18))
                    .shadow(egui::Shadow {
                        offset: [0, 12],
                        blur: 28,
                        spread: 0,
                        color: Color32::from_black_alpha(140),
                    })
                    .show(ui, |ui| {
                        // `#pa-c-import`: 30 rem wide, rows with a 0.45 rem margin and 0.4 rem of gap.
                        ui.set_width(IMPORT_CONTENT_W);
                        let s = ui.spacing_mut();
                        s.item_spacing = vec2(0.4 * REM, 0.45 * REM);
                        s.interact_size.y = 1.0;
                        ui.add_space(0.45 * REM);
                        Self::row(ui, 37.0, false, |ui| {
                            house_title(ui, "Import from PNG", 22.0, TEXT_BRIGHT);
                            // `.tgt{margin-left:auto}`: the target and the close button are pushed right
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if look::button(ui, "✕", BtnSpec::IMPORT, false, None).clicked() {
                                    acts.push(ImpAct::Close);
                                }
                                house_label(ui, &target, 18.0, LINK);
                            });
                        });
                        Self::row(ui, 37.0, false, |ui| {
                            if look::button(ui, "Load PNG…", BtnSpec::IMPORT, false, None).clicked() {
                                acts.push(ImpAct::Load);
                            }
                            house_label(ui, "zoom", 19.0, MUTED);
                            if look::button(ui, "−", BtnSpec::IMPORT, false, None).clicked() {
                                acts.push(ImpAct::Zoom(-1));
                            }
                            if look::button(ui, "＋", BtnSpec::IMPORT, false, None).clicked() {
                                acts.push(ImpAct::Zoom(1));
                            }
                        });
                        // cell / × / off / gap: two lines, because the last field does not fit in 560 px
                        let names = [("cell", 0usize, 1, 128), ("×", 1, 1, 128), ("off", 2, 0, 4096), ("", 3, 0, 4096), ("gap", 4, 0, 256), ("", 5, 0, 256)];
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.4 * REM;
                            for line in [&names[..5], &names[5..]] {
                                Self::row(ui, 32.0, false, |ui| {
                                    for &(label, k, min, max) in line {
                                        if !label.is_empty() {
                                            house_label(ui, label, 19.0, if label == "×" { TEXT } else { MUTED });
                                        }
                                        let ids = ["pa-editor/imp0", "pa-editor/imp1", "pa-editor/imp2", "pa-editor/imp3", "pa-editor/imp4", "pa-editor/imp5"];
                                        let r = Self::field(ui, ids[k], ["Cell width", "Cell height", "Offset x", "Offset y", "Gap x", "Gap y"][k], &mut self.grid_bufs[k], 76.0, Some(4), look::IMPORT_FIELD);
                                        if r.changed() {
                                            acts.push(ImpAct::Grid(k, ImportGrid::parse_input(&self.grid_bufs[k], min, max)));
                                        }
                                    }
                                });
                            }
                        });
                        self.import_canvas(ui, tex, &mut acts);
                        ui.add_space(-0.45 * REM + 0.4 * REM);
                        house_paragraph(
                            ui,
                            "Pick a frame on the right, then click a cell here to drop it in (scaled to the frame size if it differs).",
                            16.0,
                            DIM,
                        );
                    });
            });
        for a in acts {
            match a {
                ImpAct::Close => self.import_open = false,
                ImpAct::Load => out.push(Intent::PickFiles(PickPurpose::ImportFrames)),
                ImpAct::Zoom(d) => self.grid.scale = (self.grid.scale + d).clamp(1, 16),
                ImpAct::Grid(k, v) => {
                    match k {
                        0 => self.grid.cw = v,
                        1 => self.grid.ch = v,
                        2 => self.grid.ox = v,
                        3 => self.grid.oy = v,
                        4 => self.grid.gx = v,
                        _ => self.grid.gy = v,
                    }
                    self.hover = None;
                }
                ImpAct::Hover(h) => self.hover = h,
                ImpAct::Cell(c, r) => {
                    if let Some(img) = &self.import_img {
                        let t = import_cell(&mut self.session, img, &self.grid, c, r);
                        self.say(t);
                    }
                }
            }
            ctx.request_repaint();
        }
    }

    fn import_canvas(&mut self, ui: &mut Ui, tex: &Textures, acts: &mut Vec<ImpAct>) {
        let Some(img) = &self.import_img else { return };
        let g = self.grid;
        let s = g.scale as f32;
        let full = Frame::from_image(img, 0, 0, img.width as usize, img.height as usize);
        // `.canvaswrap`: the full width, the 2 px border, at most 62 vh high, the checkerboard
        // fixed to the box and not to what scrolls.
        let wrap_h = (img.height as f32 * s + 2.0 * BORDER_WIDTH)
            .min(0.62 * ui.ctx().viewport_rect().height());
        let (wrap, _) = ui.allocate_exact_size(vec2(ui.available_width(), wrap_h), Sense::hover());
        let padding_box = wrap.shrink(BORDER_WIDTH);
        checker(ui.painter(), padding_box, padding_box.min, 0.5 * REM);
        ui.painter().rect_stroke(
            wrap,
            0.0,
            Stroke::new(BORDER_WIDTH, BORDER),
            StrokeKind::Inside,
        );
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(padding_box));
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(&mut inner, |ui| {
                let (rect, resp) = ui.allocate_exact_size(
                    vec2(img.width as f32 * s, img.height as f32 * s),
                    Sense::click(),
                );
                paint_frame(ui, tex, &full, rect, Color32::WHITE);
                let stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(122, 196, 255, 128));
                for c in 0..g.cols(img.width) {
                    for r in 0..g.rows(img.height) {
                        let x = (g.ox + c * (g.cw + g.gx)) as f32 * s;
                        let y = (g.oy + r * (g.ch + g.gy)) as f32 * s;
                        ui.painter().rect_stroke(
                            Rect::from_min_size(
                                rect.min + vec2(x + 0.5, y + 0.5),
                                vec2(g.cw as f32 * s - 1.0, g.ch as f32 * s - 1.0),
                            ),
                            0.0,
                            stroke,
                            // 1 px line centred on the half pixel, as the canvas strokes it
                            StrokeKind::Middle,
                        );
                    }
                }
                let cell = resp.hover_pos().and_then(|p| {
                    g.cell_at(
                        (p.x - rect.left()) / s,
                        (p.y - rect.top()) / s,
                        (img.width, img.height),
                    )
                });
                if cell != self.hover {
                    acts.push(ImpAct::Hover(cell));
                }
                if let Some((c, r)) = self.hover {
                    let x = (g.ox + c * (g.cw + g.gx)) as f32 * s;
                    let y = (g.oy + r * (g.ch + g.gy)) as f32 * s;
                    let cr = Rect::from_min_size(
                        rect.min + vec2(x, y),
                        vec2(g.cw as f32 * s, g.ch as f32 * s),
                    );
                    ui.painter().rect_filled(
                        cr,
                        0.0,
                        Color32::from_rgba_unmultiplied(47, 102, 176, 89),
                    );
                    ui.painter().rect_stroke(
                        cr,
                        0.0,
                        Stroke::new(2.0, SELECT_RED),
                        StrokeKind::Inside,
                    );
                }
                if resp.clicked()
                    && let Some((c, r)) = cell
                {
                    acts.push(ImpAct::Cell(c, r));
                }
            });
    }

    // ---- the gallery --------------------------------------------------------------------------

    fn show_gallery(
        &mut self,
        ctx: &Context,
        tex: &Textures,
        cat: &Catalog,
        out: &mut Vec<Intent>,
    ) {
        let category = self.session.category;
        let cfg = category.cfg();
        let mut acts: Vec<GalAct> = Vec::new();
        let entries: Vec<(String, String, Option<Frame>)> = match category {
            Category::Pet => cat
                .pets_with_art()
                .into_iter()
                .map(|(k, v, e)| {
                    let label = e
                        .data
                        .name
                        .clone()
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| format!("{} {}", k.as_str(), v));
                    let th = cat.thumbnail(&e.id);
                    (e.id, label, th)
                })
                .collect(),
            _ => {
                let list = cat.category_ids(category);
                let all: Vec<(String, Option<String>)> = cat
                    .characters_with_art()
                    .into_iter()
                    .map(|e| (e.id, e.data.name))
                    .collect();
                list.into_iter()
                    .map(|id| {
                        let name = all
                            .iter()
                            .find(|(i, _)| *i == id)
                            .and_then(|(_, n)| n.clone());
                        let label = skin_label(&id, name.as_deref(), &all);
                        let th = cat.thumbnail(&id);
                        (id, label, th)
                    })
                    .collect()
            }
        };
        let new_dialog = self.new_dialog;
        Self::area(
            ctx,
            "pa-editor/gallery",
            Align2::RIGHT_TOP,
            vec2(-15.0, 74.0),
            |ui| {
                house_label(ui, "Characters", 22.0, TEXT_BRIGHT);
                ui.horizontal_wrapped(|ui| {
                    for c in [Category::Character, Category::Pet] {
                        if chip_on(ui, c.cfg().label, c == category).clicked() && c != category {
                            acts.push(GalAct::Tab(c));
                        }
                    }
                });
                egui::ScrollArea::vertical()
                    .max_height(0.6 * ctx.viewport_rect().height())
                    .min_scrolled_height(0.6 * ctx.viewport_rect().height())
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (id, label, th) in &entries {
                            pa_kit::list_row(ui, false, |ui| {
                                ui.horizontal(|ui| {
                                    if let Some(f) = th {
                                        thumb_box(
                                            ui,
                                            tex,
                                            f,
                                            vec2(f.w as f32 * 2.0, f.h as f32 * 2.0),
                                            None,
                                        );
                                    }
                                    let w = ui.available_width() - 200.0;
                                    ui.allocate_ui(vec2(w.max(40.0), 24.0), |ui| {
                                        pa_kit::user_text(
                                            ui,
                                            &pa_kit::RichText::plain(label),
                                            &mut Vec::new(),
                                        );
                                    });
                                    if btn(ui, "Edit", ButtonKind::Normal, false).clicked() {
                                        acts.push(GalAct::Edit(id.clone()));
                                    }
                                    if cfg.can_create
                                        && btn(ui, "Copy", ButtonKind::Normal, false).clicked()
                                    {
                                        acts.push(GalAct::Copy(id.clone()));
                                    }
                                    let bundled =
                                        category == Category::Pet || cat.bundled_ids.contains(id);
                                    if bundled {
                                        if btn(ui, "Reset", ButtonKind::Danger, false).clicked() {
                                            acts.push(GalAct::Reset(id.clone()));
                                        }
                                    } else if btn(ui, "Delete", ButtonKind::Danger, false).clicked()
                                    {
                                        acts.push(GalAct::Delete(id.clone(), label.clone()));
                                    }
                                });
                            });
                        }
                    });
                ui.horizontal(|ui| {
                    if cfg.can_create && btn(ui, "＋ New", ButtonKind::Primary, false).clicked() {
                        acts.push(GalAct::New);
                    }
                    if btn(ui, "Close", ButtonKind::Normal, false).clicked() {
                        acts.push(GalAct::Close);
                    }
                });
            },
        );
        if new_dialog {
            self.show_new_dialog(ctx, tex, cat, &mut acts);
        }
        if !acts.is_empty() {
            ctx.request_repaint();
        }
        for a in acts {
            match a {
                GalAct::Tab(c) => {
                    *self = Editor::open_gallery(c, cat);
                }
                GalAct::Edit(id) => {
                    if let Some(t) = cat.template(&id) {
                        self.session =
                            EditSession::from_template(category, &t, &self.session.carry());
                        self.view = View::Edit;
                    }
                }
                GalAct::Copy(id) => {
                    if let Some(t) = cat.template(&id) {
                        let ids = cat.category_ids(category);
                        self.session = EditSession::copy_of(
                            category,
                            &new_char_id(&ids),
                            &t,
                            &self.session.carry(),
                        );
                        self.view = View::Edit;
                    }
                }
                GalAct::Reset(id) => {
                    // Reset is sent without a confirmation; the list refreshes 250 ms later
                    out.push(Intent::Send(pa_net::ClientMsg::DeleteAsset {
                        asset_type: if category == Category::Pet {
                            "pet"
                        } else {
                            "character"
                        }
                        .to_owned(),
                        name: id,
                    }));
                    ctx.request_repaint_after(Duration::from_millis(250));
                }
                GalAct::Delete(id, label) => {
                    let o = dialogs::outcome();
                    let msg = format!("Delete {label}?");
                    self.modals
                        .push(dialogs::confirm("Delete", &msg, "Delete", true, o.clone()));
                    self.dialogs.push((
                        o,
                        Follow::Delete {
                            kind: "character",
                            id,
                        },
                    ));
                }
                GalAct::New => self.new_dialog = true,
                GalAct::NewBlank => {
                    let ids = cat.category_ids(category);
                    self.session =
                        EditSession::blank(category, &new_char_id(&ids), &self.session.carry());
                    self.view = View::Edit;
                    self.new_dialog = false;
                }
                GalAct::NewFrom(id) => {
                    if let Some(t) = cat.template(&id) {
                        let ids = cat.category_ids(category);
                        self.session = EditSession::copy_of(
                            category,
                            &new_char_id(&ids),
                            &t,
                            &self.session.carry(),
                        );
                        self.view = View::Edit;
                    }
                    self.new_dialog = false;
                }
                GalAct::CancelNew => self.new_dialog = false,
                GalAct::Close => self.request_leave(Leave::Close),
            }
        }
    }

    /// `New character — copy from`: every template, or a blank.
    fn show_new_dialog(
        &mut self,
        ctx: &Context,
        tex: &Textures,
        cat: &Catalog,
        acts: &mut Vec<GalAct>,
    ) {
        egui::Modal::new(Id::unique("pa-editor/new"))
            .backdrop_color(pa_kit::BACKDROP)
            .frame(EFrame::NONE)
            .show(ctx, |ui| {
                Self::panel_frame().show(ui, |ui| {
                    ui.set_max_width(30.0 * REM);
                    house_label(ui, "New character — copy from", 22.0, TEXT_BRIGHT);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
                        if btn(ui, "Blank", ButtonKind::Normal, false).clicked() {
                            acts.push(GalAct::NewBlank);
                        }
                        for e in cat.characters_with_art() {
                            if let Some(f) = cat.thumbnail(&e.id) {
                                let r = thumb_box(
                                    ui,
                                    tex,
                                    &f,
                                    vec2(f.w as f32 * 3.0, f.h as f32 * 3.0),
                                    None,
                                );
                                if r.on_hover_text(
                                    e.data.name.clone().unwrap_or_else(|| e.id.clone()),
                                )
                                .clicked()
                                {
                                    acts.push(GalAct::NewFrom(e.id.clone()));
                                }
                            }
                        }
                    });
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), 40.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            if btn(ui, "Cancel", ButtonKind::Normal, false).clicked() {
                                acts.push(GalAct::CancelNew);
                            }
                        },
                    );
                });
            });
    }
}

/// What a frame of the edit view asked for, applied after the view is drawn.
enum Act {
    Leave(Leave),
    Size(String, String),
    Dir(Dir),
    Pose(String),
    Frame(usize),
    Tool(Tool),
    Color([u8; 3]),
    Onion,
    Paste,
    Clear,
    AddFrame(&'static str),
    RemoveFrame(&'static str),
    TogglePlay(&'static str),
    PetConfig {
        active: bool,
        min: String,
        max: String,
        conc: String,
        behaviors: PetBehaviors,
    },
    SelectStart((i32, i32)),
    SelectMove((i32, i32)),
    PaintStart(Option<(i32, i32)>),
    PaintMove(Option<(i32, i32)>),
    PointerUp,
    ToggleImport,
    Pick(PickPurpose),
    Save,
    Export,
}

enum ImpAct {
    Close,
    Load,
    Zoom(i32),
    Grid(usize, i32),
    Hover(Option<(i32, i32)>),
    Cell(i32, i32),
}

enum GalAct {
    Tab(Category),
    Edit(String),
    Copy(String),
    Reset(String),
    Delete(String, String),
    New,
    NewBlank,
    NewFrom(String),
    CancelNew,
    Close,
}

/// Any image a browser opens as an `<img>`: PNG, JPEG, WebP, BMP and ICO through the still
/// decoder, and a GIF as its first frame (an `<img>` of an animated GIF draws frame 0).
pub fn decode_picked_image(bytes: &[u8]) -> Result<RgbaImage, pa_media::MediaError> {
    match pa_media::decode_still(bytes) {
        Ok(img) => Ok(img),
        Err(e) => {
            if bytes.starts_with(b"GIF8")
                && let Ok(mut frames) = pa_media::gif::decode_gif(bytes)
                && !frames.is_empty()
            {
                return Ok(frames.remove(0).image);
            }
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::decode_picked_image;

    #[test]
    fn editors_45_a_gif_is_read_as_its_first_frame() {
        // the smallest GIF there is: 1x1, colour 0 of a two-colour table is red
        let gif: [u8; 35] = [
            0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0xff,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00,
            0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
        ];
        let img = decode_picked_image(&gif).expect("a GIF opens");
        assert_eq!((img.width, img.height), (1, 1));
        assert_eq!(&img.pixels[..4], &[255, 0, 0, 255]);
        assert!(decode_picked_image(b"not an image").is_err());
    }
}
