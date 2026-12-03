//! The editor panel (`CharacterEditor.ts` edit view, EDITORS-33..46): name, size, tracks, pet
//! config, direction tabs, frame strip, paint canvas with onion skin and marquee, live preview at
//! the world cadence, save over HTTP, export, import of a character or of single frames.

use bevy::prelude::*;
use bevy::tasks::Task;
use bevy_egui::EguiContexts;
use pa_client_core::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::Viewer;
use pa_client_core::server_io::ServerAccess;
use pa_client_core::{Panels, UiFocus};

use super::gallery::{AVATAR_PREFIX, Gallery, next_char_id};
use super::gfx::{Textures, checker, paint_frame};
use super::import::{self, ImportGrid, ImportPlan};
use super::model::{Carry, Dir, EditSession, MAX_TRACK_FRAMES, Tool, encode_sheet, frame_label_for, spec_slots};
use super::sprite::Frame;
use super::{Category, EditRequest, EditorTarget};
use crate::files::{self, Accept, PickedFile};
use crate::http::{self, Reply, Request};
use crate::shared::PetBehaviors;

const STATUS_MS: f64 = 1.6;
const STATUS_OK: Color32 = Color32::from_rgb(0x7f, 0xbf, 0x6a);
const STATUS_ERR: Color32 = Color32::from_rgb(0xe2, 0x58, 0x5a);
const SELECTION: Color32 = Color32::from_rgb(0xff, 0xd3, 0x4d);

/// What a pending confirmation does when accepted.
enum Confirm {
    /// `Discard unsaved changes?` → close the editor (and open this panel, if any).
    Discard(Option<&'static str>),
    /// `Replace <name> with <file>?`
    Replace(Box<ImportPlan>),
}

/// The frame importer's side panel (EDITORS-45).
#[derive(Default)]
struct ImportPanel {
    open: bool,
    image: Option<crate::media::RgbaImage>,
    grid: ImportGrid,
    texts: [String; 6],
    pick: Option<Task<Vec<PickedFile>>>,
    hover: Option<(i32, i32)>,
}

/// The editor's state. The geometry, frame, direction and preview pose carry over from one session
/// to the next (they are fields of the one editor object in the TypeScript).
#[derive(Resource, Default)]
pub struct EditorUi {
    session: Option<EditSession>,
    carry: Carry,
    back_to: Option<&'static str>,
    /// Waiting for the template's pixels.
    waiting: Option<EditRequest>,
    status: Option<(String, f64, bool)>,
    name_text: String,
    size_text: (String, String),
    pet_text: (String, String, String),
    preview_idx: usize,
    preview_last: f64,
    preview_seen: u32,
    painting: bool,
    select_start: Option<(i32, i32)>,
    save: Option<Task<Reply>>,
    /// After a save: reload the entry once its art changed (URL before the save, deadline).
    reload: Option<(Option<String>, f64)>,
    import: ImportPanel,
    pick_char: Option<Task<Vec<PickedFile>>>,
    confirm: Option<Confirm>,
    was_open: bool,
}

impl EditorUi {
    fn say(&mut self, now: f64, text: impl Into<String>) {
        self.status = Some((text.into(), now, false));
    }
    fn err(&mut self, now: f64, text: impl Into<String>) {
        self.status = Some((text.into(), now, true));
    }

    fn adopt(&mut self, s: EditSession) {
        self.name_text = s.name.clone().unwrap_or_default();
        self.size_text = (s.w.to_string(), s.h.to_string());
        if let Some(p) = s.pet_config {
            self.pet_text = (
                p.min_sec.to_string(),
                p.max_sec.to_string(),
                p.max_concurrent.to_string(),
            );
        }
        self.preview_idx = 0;
        self.preview_seen = s.preview_restarts;
        self.session = Some(s);
    }

    /// Start editing what `req` names, once its pixels are there. True when the session began.
    fn begin(&mut self, req: &EditRequest, gallery: &mut Gallery, access: &ServerAccess) -> bool {
        let cat = req.category;
        let carry = self
            .session
            .as_ref()
            .map(EditSession::carry)
            .unwrap_or_else(|| self.carry.clone());
        let s = if let Some(c) = &req.composed {
            // The generator's Edit pixels: open on what it composed (the TS opened on the
            // previously registered sheet — editors.md §3.8's recorded defect, fixed here).
            let id = req.id.clone().unwrap_or_default();
            let tpl = super::model::Template {
                id: id.clone(),
                name: Some(super::generator::AVATAR_NAME.into()),
                spec: Some(c.spec.clone()),
                pet_config: None,
                work: c.work.clone(),
            };
            EditSession::from_template(cat, &tpl, &carry)
        } else {
            match &req.id {
                None => EditSession::blank(cat, &next_char_id(gallery), &carry),
                Some(id) => match gallery.template(access, id) {
                    Some(t) => EditSession::from_template(cat, &t, &carry),
                    None => return false,
                },
            }
        };
        self.back_to = req.back_to;
        self.status = None;
        self.reload = None;
        self.adopt(s);
        true
    }
}

fn title(cat: Category) -> &'static str {
    match cat {
        Category::Character => "Avatars",
        Category::Pet => "Pets",
        Category::Avatar => "My Avatar",
    }
}

/// The editor panel system.
#[allow(clippy::too_many_arguments)]
pub fn editor_panel(
    mut contexts: EguiContexts,
    mut panels: ResMut<Panels>,
    mut ui_state: ResMut<EditorUi>,
    mut target: ResMut<EditorTarget>,
    mut gallery: ResMut<Gallery>,
    viewer: Option<Res<Viewer>>,
    access: Option<Res<ServerAccess>>,
    focus: Res<UiFocus>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let st = &mut *ui_state;
    let now = ctx.input(|i| i.time);
    let open = panels.is_open("editor");
    let Some(access) = access else { return Ok(()) };

    // Closed from outside (a menu) while dirty: keep it open and ask (setMenu's confirmLeave).
    if !open && st.was_open {
        if st.session.as_ref().is_some_and(|s| s.dirty) && st.confirm.is_none() {
            panels.open("editor");
            st.confirm = Some(Confirm::Discard(None));
        } else {
            close(st);
        }
    }
    let open = panels.is_open("editor");
    st.was_open = open;
    if !open {
        return Ok(());
    }

    // A new request, or the default: the viewer's own avatar.
    if let Some(req) = target.request.take() {
        st.session = None;
        st.waiting = Some(req);
    } else if st.session.is_none() && st.waiting.is_none() {
        let me = viewer
            .as_ref()
            .map(|v| format!("{AVATAR_PREFIX}{}", v.user_id))
            .unwrap_or_default();
        st.waiting = Some(EditRequest {
            category: Category::Avatar,
            id: Some(me),
            back_to: Some("settings"),
            composed: None,
        });
    }
    if let Some(req) = st.waiting.clone()
        && st.begin(&req, &mut gallery, &access)
    {
        st.waiting = None;
    }

    poll_tasks(st, &mut gallery, &access, now);

    // A press anywhere outside the chrome leaves the editor (EDITORS-74).
    let pressed_outside = ctx.input(|i| i.pointer.any_pressed()) && !focus.pointer && !ctx.is_pointer_over_egui();
    if pressed_outside && st.confirm.is_none() {
        leave(st, &mut panels, None);
    }

    let mut want_open = true;
    let w = 26.0 * tok::REM;
    let default_pos = Pos2::new(ctx.content_rect().right() - w - 40.0, 56.0);
    let head = st
        .session
        .as_ref()
        .map(|s| format!("{} · {}", title(s.category), s.display_name()))
        .unwrap_or_else(|| "Editor".into());
    let mut action = None;
    kit::panel(&ctx, "pa-editor", &head, &mut want_open, default_pos, w, |ui| {
        egui::ScrollArea::vertical()
            .max_height(ctx.content_rect().height() - 120.0)
            .show(ui, |ui| {
                action = body(ui, st, &mut gallery, &access, now);
            });
    });
    if !want_open {
        leave(st, &mut panels, None);
    }
    match action {
        Some(Act::Back) => {
            let back = st.back_to;
            leave(st, &mut panels, back);
        }
        Some(Act::Generator) => panels.open("avatar-creator"),
        None => {}
    }
    import_panel(&ctx, st, now);
    confirm_dialogs(&ctx, st, &mut panels, now);
    if st.session.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    Ok(())
}

enum Act {
    Back,
    Generator,
}

fn close(st: &mut EditorUi) {
    if let Some(s) = st.session.take() {
        st.carry = s.carry();
    }
    st.waiting = None;
    st.confirm = None;
    st.import.open = false;
    st.painting = false;
    st.select_start = None;
    st.was_open = false;
}

/// `confirmDiscard` then close (and open `then`).
fn leave(st: &mut EditorUi, panels: &mut Panels, then: Option<&'static str>) {
    if st.session.as_ref().is_some_and(|s| s.dirty) {
        st.confirm = Some(Confirm::Discard(then));
        return;
    }
    close(st);
    panels.close("editor");
    if let Some(p) = then {
        panels.open(p);
    }
}

fn poll_tasks(st: &mut EditorUi, gallery: &mut Gallery, access: &ServerAccess, now: f64) {
    if let Some(t) = st.save.as_mut()
        && let Some(r) = http::poll(t)
    {
        st.save = None;
        if let Some(s) = st.session.as_mut() {
            if r.ok() {
                let msg = s.saved_ok();
                let before = gallery.entry(&s.id).and_then(|e| e.url.clone());
                st.reload = Some((before, now + 5.0));
                st.say(now, msg);
            } else {
                st.err(now, format!("Not saved: {}", r.reason()));
            }
        }
    }
    // Reload the entry once the re-broadcast landed and its new sheet arrived (at least 250 ms
    // after the save, as the TypeScript's timer; never the old pixels).
    if let Some((before, deadline)) = st.reload.clone()
        && let Some(s) = st.session.as_ref()
    {
        let id = s.id.clone();
        let changed = gallery.entry(&id).is_some_and(|e| e.url != before || before.is_none());
        if changed {
            if let Some(t) = gallery.template(access, &id) {
                let restarts = st.preview_seen;
                if let Some(s) = st.session.as_mut() {
                    s.reload_from(&t);
                    st.name_text = s.name.clone().unwrap_or_default();
                    st.size_text = (s.w.to_string(), s.h.to_string());
                }
                st.preview_seen = restarts;
                st.reload = None;
            }
        } else if now > deadline {
            st.reload = None;
        }
    }
    if let Some(t) = st.pick_char.as_mut()
        && let Some(files) = http::poll(t)
    {
        st.pick_char = None;
        if files.is_empty() {
            return;
        }
        if let Some(s) = st.session.as_ref() {
            match import::plan_import(s, &files) {
                Ok(plan) => st.confirm = Some(Confirm::Replace(Box::new(plan))),
                Err(e) => st.err(now, e),
            }
        }
    }
    if let Some(t) = st.import.pick.as_mut()
        && let Some(files) = http::poll(t)
    {
        st.import.pick = None;
        if let Some(f) = files.into_iter().next() {
            match crate::media::decode_picture(&f.bytes) {
                Ok(img) => {
                    if let Some(s) = st.session.as_ref() {
                        st.import.grid = ImportGrid::after_load(s.w, s.h, img.width);
                    }
                    let g = st.import.grid;
                    st.import.texts = [g.cw, g.ch, g.ox, g.oy, g.gx, g.gy].map(|n| n.to_string());
                    st.import.image = Some(img);
                    st.import.hover = None;
                }
                Err(_) => st.err(now, "Could not load image"),
            }
        }
    }
}

fn body(ui: &mut Ui, st: &mut EditorUi, gallery: &mut Gallery, access: &ServerAccess, now: f64) -> Option<Act> {
    let mut act = None;
    ui.horizontal(|ui| {
        if kit::button(ui, "← Back", Tone::Plain).clicked() {
            act = Some(Act::Back);
        }
    });
    if st.session.is_none() {
        let waiting = st.waiting.clone();
        match waiting {
            Some(req)
                if req
                    .id
                    .as_ref()
                    .is_some_and(|id| gallery.entry(id).is_some_and(|e| e.url.is_some())) =>
            {
                kit::caption(ui, "Loading…");
            }
            Some(req) if req.category == Category::Avatar => {
                ui.label("You have no avatar of your own yet.");
                if kit::button(ui, "✨ Create", Tone::Primary).clicked() {
                    act = Some(Act::Generator);
                }
            }
            Some(_) => kit::caption(ui, "That template has no art to edit."),
            None => {}
        }
        return act;
    }
    let tex = Textures::of(ui.ctx());
    name_and_size(ui, st, now);
    pet_config_row(ui, st);
    tracks(ui, st, now);
    directions_and_strip(ui, st, &tex);
    tools(ui, st, now);
    canvas(ui, st, &tex, now);
    preview(ui, st, &tex, now);
    actions(ui, st, gallery, access, now);
    status_line(ui, st, now);
    act
}

fn name_and_size(ui: &mut Ui, st: &mut EditorUi, now: f64) {
    let Some(s) = st.session.as_mut() else { return };
    ui.horizontal(|ui| {
        if !s.cfg().derived_name {
            let r = ui.add(
                egui::TextEdit::singleline(&mut st.name_text)
                    .hint_text("char name")
                    .char_limit(32)
                    .desired_width(150.0)
                    .background_color(tok::DEEP_INSET),
            );
            if r.changed() {
                // sanitizeName on every keystroke; the field shows the cleaned value.
                st.name_text = s.set_name(&st.name_text);
            }
        }
        kit::caption(ui, "W");
        let rw = ui.add(
            egui::TextEdit::singleline(&mut st.size_text.0)
                .desired_width(32.0)
                .background_color(tok::DEEP_INSET),
        );
        kit::caption(ui, "H");
        let rh = ui.add(
            egui::TextEdit::singleline(&mut st.size_text.1)
                .desired_width(32.0)
                .background_color(tok::DEEP_INSET),
        );
        // Commit on `change` (Enter or blur), not per keystroke.
        if rw.lost_focus() || rh.lost_focus() {
            match s.commit_size(&st.size_text.0, &st.size_text.1) {
                Ok(_) => {}
                Err(e) => st.status = Some((e, now, true)),
            }
            st.size_text = (s.w.to_string(), s.h.to_string());
        }
    });
}

fn pet_config_row(ui: &mut Ui, st: &mut EditorUi) {
    let Some(s) = st.session.as_mut() else { return };
    let Some(cfg) = s.pet_config else { return };
    let (chase_label, flee_label) = super::model::pet_relation_labels(s.pet_kind());
    let mut active = cfg.active;
    let mut b: PetBehaviors = cfg.behaviors;
    let mut changed = false;
    kit::inset_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            changed |= ui.checkbox(&mut active, "Active").changed();
            kit::caption(ui, "every");
            let num = |ui: &mut Ui, t: &mut String| {
                ui.add(
                    egui::TextEdit::singleline(t)
                        .desired_width(40.0)
                        .background_color(tok::DEEP_INSET),
                )
                .lost_focus()
            };
            changed |= num(ui, &mut st.pet_text.0);
            ui.label("–");
            changed |= num(ui, &mut st.pet_text.1);
            kit::caption(ui, "s · max");
            changed |= num(ui, &mut st.pet_text.2);
        });
        ui.horizontal_wrapped(|ui| {
            changed |= ui.checkbox(&mut b.rest, "Rest").changed();
            changed |= ui.checkbox(&mut b.feed_drink, "Feed & drink").changed();
            changed |= ui.checkbox(&mut b.talk, "Talk").changed();
            if let Some(l) = &chase_label {
                changed |= ui.checkbox(&mut b.chase, l.as_str()).changed();
            }
            if let Some(l) = &flee_label {
                changed |= ui.checkbox(&mut b.flee, l.as_str()).changed();
            }
        });
    });
    if changed {
        s.apply_pet_config(active, &st.pet_text.0, &st.pet_text.1, &st.pet_text.2, b);
        if let Some(p) = s.pet_config {
            st.pet_text = (
                p.min_sec.to_string(),
                p.max_sec.to_string(),
                p.max_concurrent.to_string(),
            );
        }
    }
}

fn tracks(ui: &mut Ui, st: &mut EditorUi, now: f64) {
    let Some(s) = st.session.as_mut() else { return };
    let defs = s.cfg().tracks;
    let slots = spec_slots(&s.spec, defs);
    let mut status = None;
    ui.horizontal_wrapped(|ui| {
        for d in defs {
            match slots.iter().find(|sl| sl.name == d.name) {
                None => {
                    if kit::button(ui, format!("＋ {} track", d.label), Tone::Plain).clicked()
                        && let Err(e) = s.add_track_frame(d.name)
                    {
                        status = Some(e);
                    }
                }
                Some(sl) => {
                    kit::inset_frame()
                        .inner_margin(egui::Margin::symmetric(4, 2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(d.label);
                                if ui
                                    .add_enabled(sl.count > d.min as usize, egui::Button::new("−"))
                                    .clicked()
                                {
                                    s.remove_track_frame(d.name);
                                }
                                ui.label(RichText::new(format!("{}f", sl.count)).color(tok::MUTED));
                                if ui
                                    .add_enabled(sl.count < MAX_TRACK_FRAMES as usize, egui::Button::new("+"))
                                    .clicked()
                                    && let Err(e) = s.add_track_frame(d.name)
                                {
                                    status = Some(e);
                                }
                                let label = if sl.play == crate::shared::Play::PingPong {
                                    "⇄ ping-pong"
                                } else {
                                    "→ loop"
                                };
                                if ui.button(label).on_hover_text("Toggle playback order").clicked() {
                                    s.toggle_track_play(d.name);
                                }
                            });
                        });
                }
            }
        }
    });
    if let Some(e) = status {
        st.err(now, e);
    }
}

fn directions_and_strip(ui: &mut Ui, st: &mut EditorUi, tex: &Textures) {
    let Some(s) = st.session.as_mut() else { return };
    let mut dir = s.dir;
    if kit::segmented(ui, &mut dir, &Dir::ALL.map(|d| (d, d.label()))) {
        s.set_dir(dir);
    }
    let scale = (56.0 / s.h as f32).round().clamp(1.0, 3.0);
    let size = Vec2::new(s.w as f32 * scale, s.h as f32 * scale);
    egui::ScrollArea::horizontal()
        .id_salt("pa-editor-strip")
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                for i in 0..s.frames_in(s.dir) {
                    let Some(f) = s.dir_frame(s.dir, i) else { continue };
                    ui.vertical(|ui| {
                        let sel = (i == s.frame).then_some(tok::PRIMARY_TOP);
                        if super::gfx::thumb_box(ui, tex, &f, size, sel).clicked() {
                            s.frame = i;
                        }
                        ui.label(
                            RichText::new(frame_label_for(&s.spec, i, s.cfg().tracks))
                                .size(11.0)
                                .color(tok::DIM),
                        );
                    });
                }
            });
        });
}

fn tools(ui: &mut Ui, st: &mut EditorUi, now: f64) {
    let Some(s) = st.session.as_mut() else { return };
    let mut status = None;
    ui.horizontal_wrapped(|ui| {
        let mut tool = s.tool;
        if kit::segmented(
            ui,
            &mut tool,
            &[
                (Tool::Paint, "Paint"),
                (Tool::Erase, "Erase"),
                (Tool::Pick, "Pick"),
                (Tool::Select, "Select"),
            ],
        ) {
            s.tool = tool;
        }
        if kit::button(ui, "Paste", Tone::Plain).clicked() {
            status = Some(s.paste());
        }
        let mut rgb = [s.color[0], s.color[1], s.color[2]];
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            s.color = [rgb[0], rgb[1], rgb[2], 255];
            s.tool = Tool::Paint;
        }
        ui.checkbox(&mut s.onion, "Onion");
        if kit::button(ui, "Clear current frame", Tone::Plain).clicked() {
            s.clear_current_frame();
        }
    });
    if let Some(m) = status {
        st.say(now, m);
    }
}

fn canvas(ui: &mut Ui, st: &mut EditorUi, tex: &Textures, now: f64) {
    let Some(s) = st.session.as_mut() else { return };
    let (w, h) = (s.w as f32, s.h as f32);
    let cell = (340.0 / w).floor().min((460.0 / h).floor()).clamp(2.0, 13.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w * cell, h * cell), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    checker(&painter, rect, rect.min, cell);
    if s.onion
        && s.frame > 0
        && let Some(prev) = s.dir_frame(s.dir, s.frame - 1)
    {
        paint_frame(ui, tex, &prev, rect, Color32::from_white_alpha(64));
    }
    if let Some(f) = s.dir_frame(s.dir, s.frame) {
        // Painted cell by cell rather than through the texture cache: it changes per stroke.
        for y in 0..f.h {
            for x in 0..f.w {
                let p = f.px[y * f.w + x];
                if p[3] == 0 {
                    continue;
                }
                let r = Rect::from_min_size(
                    rect.min + Vec2::new(x as f32 * cell, y as f32 * cell),
                    Vec2::splat(cell),
                );
                painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]));
            }
        }
    }
    let grid = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 15));
    for x in 1..s.w {
        let px = rect.left() + x as f32 * cell;
        painter.line_segment([Pos2::new(px, rect.top()), Pos2::new(px, rect.bottom())], grid);
    }
    for y in 1..s.h {
        let py = rect.top() + y as f32 * cell;
        painter.line_segment([Pos2::new(rect.left(), py), Pos2::new(rect.right(), py)], grid);
    }
    if let Some(sel) = s.selection {
        let r = Rect::from_min_size(
            rect.min + Vec2::new(sel.x as f32 * cell, sel.y as f32 * cell),
            Vec2::new(sel.w as f32 * cell, sel.h as f32 * cell),
        );
        let pts = [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
            r.left_top(),
        ];
        for seg in pts.windows(2) {
            painter.extend(egui::Shape::dashed_line(
                &[seg[0], seg[1]],
                Stroke::new(2.0, SELECTION),
                4.0,
                3.0,
            ));
        }
    }
    let to_cell = |p: Pos2| {
        (
            ((p.x - rect.left()) / rect.width() * w).floor() as i32,
            ((p.y - rect.top()) / rect.height() * h).floor() as i32,
        )
    };
    let pointer = ui.input(|i| i.pointer.interact_pos());
    if resp.is_pointer_button_down_on() && !st.painting && st.select_start.is_none() {
        if let Some(p) = pointer {
            let c = to_cell(p);
            if s.tool == Tool::Select {
                let start = (c.0.clamp(0, s.w as i32 - 1), c.1.clamp(0, s.h as i32 - 1));
                st.select_start = Some(start);
                s.select_between(start, start);
            } else {
                st.painting = true;
                s.apply_tool(c.0, c.1);
            }
        }
    } else if st.painting {
        if let Some(p) = pointer
            && ui.input(|i| i.pointer.any_down())
        {
            let c = to_cell(p);
            if s.tool != Tool::Pick {
                s.apply_tool(c.0, c.1);
            }
        }
    } else if let Some(start) = st.select_start
        && let Some(p) = pointer
    {
        s.select_between(start, to_cell(p));
    }
    if ui.input(|i| i.pointer.any_released()) {
        st.painting = false;
        if st.select_start.take().is_some()
            && let Some(m) = s.copy_selection()
        {
            st.status = Some((m, now, false));
        }
    }
}

fn preview(ui: &mut Ui, st: &mut EditorUi, tex: &Textures, now: f64) {
    let Some(s) = st.session.as_mut() else { return };
    let options = s.pose_options();
    if s.preview_restarts != st.preview_seen {
        st.preview_seen = s.preview_restarts;
        st.preview_idx = 0;
        st.preview_last = now;
    }
    let mut pose = s.preview_pose.clone();
    ui.horizontal(|ui| {
        kit::caption(ui, "Preview");
        egui::ComboBox::from_id_salt("pa-editor-pose")
            .selected_text(
                options
                    .iter()
                    .find(|o| o.0 == pose)
                    .map(|o| o.1.clone())
                    .unwrap_or_default(),
            )
            .show_ui(ui, |ui| {
                for (n, l) in &options {
                    ui.selectable_value(&mut pose, n.clone(), l);
                }
            });
    });
    if pose != s.preview_pose {
        s.set_preview_pose(&pose);
        st.preview_seen = s.preview_restarts;
        st.preview_idx = 0;
        st.preview_last = now;
    }
    let seq = s.pose_frames(&s.preview_pose);
    let ms = f64::from(s.preview_frame_ms(&s.preview_pose));
    if ms > 0.0 && seq.len() > 1 && (now - st.preview_last) * 1000.0 >= ms {
        st.preview_idx += 1;
        st.preview_last = now;
    }
    let n = seq.len().max(1);
    let idx = seq.get(st.preview_idx % n).copied().unwrap_or(0);
    let frame = s
        .dir_frame(s.dir, idx)
        .or_else(|| s.dir_frame(s.dir, s.frames_in(s.dir).saturating_sub(1)));
    let box_h = 5.0 * tok::REM;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), box_h), Sense::hover());
    ui.painter().rect_filled(rect, 4.0, tok::DEEP_INSET);
    if let Some(f) = frame {
        let scale = ((box_h - 8.0) / f.h.max(1) as f32).floor().max(1.0);
        let size = Vec2::new(f.w as f32 * scale, f.h as f32 * scale);
        let r = Rect::from_min_size(
            Pos2::new(rect.center().x - size.x / 2.0, rect.bottom() - 4.0 - size.y),
            size,
        );
        paint_frame(ui, tex, &f, r, Color32::WHITE);
    }
}

fn save_route(s: &EditSession) -> String {
    match s.category {
        Category::Character => format!("/art/asset/character/{}", http::enc(&s.id)),
        Category::Pet => format!("/art/asset/pet/{}", http::enc(&s.id)),
        Category::Avatar => "/art/avatar".into(),
    }
}

/// `saveSheetHttp`: the PNG as the body, the metadata in `X-Pixel-Sheet`.
pub fn sheet_request(path: String, png: Vec<u8>, header: &str) -> Request {
    Request::new("POST", path)
        .header("Content-Type", "application/octet-stream")
        .header("X-Pixel-Sheet", header)
        .bytes(png)
}

fn actions(ui: &mut Ui, st: &mut EditorUi, _gallery: &mut Gallery, access: &ServerAccess, now: f64) {
    let Some(s) = st.session.as_mut() else { return };
    let mut status: Option<(String, bool)> = None;
    ui.horizontal_wrapped(|ui| {
        let can = s.can_save();
        let r = ui
            .add_enabled_ui(can, |ui| kit::button(ui, "Save", Tone::Primary))
            .inner;
        let r = if can {
            r
        } else {
            r.on_disabled_hover_text(EditSession::SAVE_DISABLED_TIP)
        };
        if r.clicked() {
            match s.prepare_save() {
                Err(e) => status = Some((e, true)),
                Ok(()) => {
                    let work = s.work.clone();
                    let (w, h) = (s.w as usize, s.h as usize);
                    let header = s.sheet_header();
                    let path = save_route(s);
                    let access = access.clone();
                    st.save = Some(http::spawn_future(async move {
                        let img = encode_sheet(&work, w, h);
                        match crate::media::encode_png(&img) {
                            Ok(png) => http::send(&access, sheet_request(path, png, &header)).await,
                            Err(e) => Reply {
                                status: 0,
                                body: format!("Could not encode the sheet: {e}").into_bytes(),
                            },
                        }
                    }));
                }
            }
        }
        if kit::button(ui, "Export", Tone::Plain).clicked() {
            s.ensure_left();
            let stem = s.export_stem();
            status = Some((s.export_status().to_owned(), false));
            if let Ok(png) = s.sheet_png() {
                files::download(&format!("{stem}.png"), png);
            }
            if !s.is_default_layout() {
                files::download(&format!("{stem}.json"), s.export_manifest().into_bytes());
            }
        }
        if kit::button(ui, "⇩ Import character…", Tone::Plain).clicked() && st.pick_char.is_none() {
            st.pick_char = Some(files::pick(Accept::PngAndJson, true));
        }
        let label = if st.import.open {
            "⇪ Import frames ✓"
        } else {
            "⇪ Import frames…"
        };
        if kit::button(ui, label, Tone::Plain).clicked() {
            st.import.open = !st.import.open;
        }
    });
    if st.save.is_some() {
        kit::caption(ui, "Saving…");
    }
    if let Some((m, e)) = status {
        if e { st.err(now, m) } else { st.say(now, m) }
    }
}

fn status_line(ui: &mut Ui, st: &mut EditorUi, now: f64) {
    let Some((text, at, err)) = st.status.clone() else {
        ui.add_space(14.0);
        return;
    };
    // Shown fully for 1.6 s, then faded over 0.4 s (refusals stay up: they need reading).
    let age = now - at;
    let alpha = if err || age < STATUS_MS {
        1.0
    } else {
        (1.0 - (age - STATUS_MS) / 0.4).max(0.0)
    };
    let c = if err { STATUS_ERR } else { STATUS_OK };
    ui.label(RichText::new(text).color(c.gamma_multiply(alpha as f32)));
}

fn import_panel(ctx: &egui::Context, st: &mut EditorUi, now: f64) {
    if !st.import.open || st.session.is_none() {
        return;
    }
    let mut open = true;
    let target = st
        .session
        .as_ref()
        .map(|s| {
            format!(
                "→ {} · {}",
                s.dir.label(),
                frame_label_for(&s.spec, s.frame, s.cfg().tracks)
            )
        })
        .unwrap_or_default();
    let mut clicked = None;
    kit::panel(
        ctx,
        "pa-editor-import",
        "Import from PNG",
        &mut open,
        Pos2::new(16.0, 56.0),
        28.0 * tok::REM,
        |ui| {
            kit::caption(ui, &target);
            ui.horizontal(|ui| {
                if kit::button(ui, "Load PNG…", Tone::Plain).clicked() && st.import.pick.is_none() {
                    st.import.pick = Some(files::pick(Accept::Png, false));
                }
                if kit::button(ui, "−", Tone::Plain).clicked() {
                    st.import.grid.scale = (st.import.grid.scale - 1).max(1);
                }
                if kit::button(ui, "＋", Tone::Plain).clicked() {
                    st.import.grid.scale = (st.import.grid.scale + 1).min(16);
                }
            });
            kit::caption(
                ui,
                "Pick a frame on the right, then click a cell here to drop it in (scaled to the frame size if it differs).",
            );
            let labels = ["cell w", "cell h", "off x", "off y", "gap x", "gap y"];
            let bounds = [(1, 128), (1, 128), (0, 4096), (0, 4096), (0, 256), (0, 256)];
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                for (i, l) in labels.iter().enumerate() {
                    kit::caption(ui, l);
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut st.import.texts[i])
                                .desired_width(36.0)
                                .background_color(tok::DEEP_INSET),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                }
            });
            if changed {
                let v: Vec<i32> = (0..6)
                    .map(|i| ImportGrid::parse_input(&st.import.texts[i], bounds[i].0, bounds[i].1))
                    .collect();
                let g = &mut st.import.grid;
                (g.cw, g.ch, g.ox, g.oy, g.gx, g.gy) = (v[0], v[1], v[2], v[3], v[4], v[5]);
                st.import.hover = None;
            }
            let Some(img) = st.import.image.as_ref() else { return };
            let g = st.import.grid;
            let scale = g.scale as f32;
            egui::ScrollArea::both().max_height(420.0).show(ui, |ui| {
                let size = Vec2::new(img.width as f32 * scale, img.height as f32 * scale);
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                let frame = Frame::from_image(img, 0, 0, img.width as usize, img.height as usize);
                checker(ui.painter(), rect, rect.min, 8.0);
                paint_frame(ui, &Textures::of(ui.ctx()), &frame, rect, Color32::WHITE);
                let line = Stroke::new(1.0, Color32::from_rgba_unmultiplied(231, 218, 0, 120));
                for r in 0..g.rows(img.height) {
                    for c in 0..g.cols(img.width) {
                        let cr = Rect::from_min_size(
                            rect.min
                                + Vec2::new(
                                    (g.ox + c * (g.cw + g.gx)) as f32 * scale,
                                    (g.oy + r * (g.ch + g.gy)) as f32 * scale,
                                ),
                            Vec2::new(g.cw as f32 * scale, g.ch as f32 * scale),
                        );
                        ui.painter().rect_stroke(cr, 0.0, line, egui::StrokeKind::Inside);
                        if st.import.hover == Some((c, r)) {
                            ui.painter()
                                .rect_filled(cr, 0.0, Color32::from_rgba_unmultiplied(231, 218, 0, 50));
                        }
                    }
                }
                st.import.hover = resp.hover_pos().and_then(|p| {
                    g.cell_at(
                        (p.x - rect.left()) / scale,
                        (p.y - rect.top()) / scale,
                        (img.width, img.height),
                    )
                });
                if resp.clicked() {
                    clicked = st.import.hover;
                }
            });
        },
    );
    if let (Some((c, r)), Some(img), Some(s)) = (clicked, st.import.image.clone(), st.session.as_mut()) {
        let msg = import::import_cell(s, &img, &st.import.grid, c, r);
        st.say(now, msg);
    }
    if !open {
        st.import.open = false;
    }
}

fn confirm_dialogs(ctx: &egui::Context, st: &mut EditorUi, panels: &mut Panels, now: f64) {
    let Some(c) = st.confirm.as_ref() else { return };
    match c {
        Confirm::Discard(then) => {
            let then = *then;
            match kit::dialog(
                ctx,
                "pa-editor-discard",
                "Unsaved changes",
                "Discard unsaved changes?",
                &[("Discard", Tone::Danger), ("Cancel", Tone::Plain)],
            ) {
                Some(0) => {
                    close(st);
                    panels.close("editor");
                    if let Some(p) = then {
                        panels.open(p);
                    }
                }
                Some(_) => {
                    st.confirm = None;
                    panels.open("editor");
                    st.was_open = true;
                }
                None => {}
            }
        }
        Confirm::Replace(plan) => {
            let msg = st
                .session
                .as_ref()
                .map(|s| import::confirm_message(s, plan))
                .unwrap_or_default();
            match kit::dialog(
                ctx,
                "pa-editor-replace",
                "Import character",
                &msg,
                &[("Replace", Tone::Danger), ("Cancel", Tone::Plain)],
            ) {
                Some(0) => {
                    if let (Some(Confirm::Replace(plan)), Some(s)) = (st.confirm.take(), st.session.as_mut()) {
                        let m = import::apply_import(s, &plan);
                        st.size_text = (s.w.to_string(), s.h.to_string());
                        st.say(now, m);
                    }
                }
                Some(_) => st.confirm = None,
                None => {}
            }
        }
    }
}
