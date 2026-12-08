//! The editor panel (`CharacterEditor.ts` edit view, EDITORS-33..46): name, size, tracks, pet
//! config, direction tabs, frame strip, paint canvas with onion skin and marquee, live preview at
//! the world cadence, save over HTTP, export, import of a character or of single frames.

use bevy::prelude::*;
use bevy::tasks::Task;
use bevy_egui::EguiContexts;
use pa_client_core::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::Viewer;
use pa_client_core::server_io::ServerAccess;
use pa_client_core::{Panels, UiFocus};

use super::gallery::{AVATAR_PREFIX, Gallery, next_char_id};
use super::chrome;
use super::gfx::{Textures, paint_frame};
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

    let mut action = None;
    // `#pa-chars`: 26 rem wide at .75 rem from the right and 3.7 rem from the top, as tall as
    // its content up to the window less 4.7 rem.
    let screen = ctx.content_rect();
    chrome::side_panel(
        &ctx,
        "pa-editor",
        egui::Align2::RIGHT_TOP,
        Vec2::new(-0.75 * tok::REM, kit::POPOVER_TOP),
        26.0 * tok::REM,
        (screen.height() - 4.7 * tok::REM).max(120.0),
        28.0,
        |ui| {
            action = body(ui, st, &mut gallery, &access, now);
        },
    );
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


const PAD_BTN: Vec2 = Vec2::new(12.0, 8.0);
const PAD_TAB: Vec2 = Vec2::new(16.0, 8.0);
const PAD_SMALL: Vec2 = Vec2::new(10.0, 5.0);
/// The ground behind the panel's checkered boxes.
const SURFACE: Color32 = tok::SURFACE;

fn body(ui: &mut Ui, st: &mut EditorUi, gallery: &mut Gallery, access: &ServerAccess, now: f64) -> Option<Act> {
    let mut act = None;
    if st.session.is_none() {
        let back = chrome::button_item(ui, "← Back", 20.0, PAD_BTN, 20.0);
        let r = chrome::row(ui, 10.0, &[back]);
        if chrome::button(ui, r[0], "← Back", 20.0, false, true).clicked() {
            act = Some(Act::Back);
        }
        ui.add_space(chrome::BLOCK_GAP);
        let waiting = st.waiting.clone();
        match waiting {
            Some(req)
                if req
                    .id
                    .as_ref()
                    .is_some_and(|id| gallery.entry(id).is_some_and(|e| e.url.is_some())) =>
            {
                text_line(ui, "Loading…", 20.0, tok::MUTED);
            }
            Some(req) if req.category == Category::Avatar => {
                text_line(ui, "You have no avatar of your own yet.", 20.0, tok::TEXT);
                ui.add_space(chrome::BLOCK_GAP);
                let it = chrome::button_item(ui, "✨ Create", 20.0, PAD_BTN, 24.0);
                let r = chrome::row(ui, 10.0, &[it]);
                if chrome::button(ui, r[0], "✨ Create", 20.0, true, true).clicked() {
                    act = Some(Act::Generator);
                }
            }
            Some(_) => text_line(ui, "That template has no art to edit.", 20.0, tok::MUTED),
            None => {}
        }
        return act;
    }
    let tex = Textures::of(ui.ctx());
    if head_row(ui, st) {
        act = Some(Act::Back);
    }
    ui.add_space(chrome::BLOCK_GAP);
    size_row(ui, st, now);
    ui.add_space(chrome::BLOCK_GAP);
    if pet_config_rows(ui, st) {
        ui.add_space(chrome::BLOCK_GAP);
    }
    dirs_row(ui, st);
    ui.add_space(chrome::BLOCK_GAP);
    preview_row(ui, st, &tex, now);
    ui.add_space(chrome::BLOCK_GAP);
    strip(ui, st, &tex);
    ui.add_space(chrome::BLOCK_GAP);
    tools_row(ui, st, now);
    ui.add_space(chrome::BLOCK_GAP);
    paint_canvas(ui, st, &tex, now);
    ui.add_space(chrome::BLOCK_GAP);
    tracks(ui, st, now);
    ui.add_space(chrome::BLOCK_GAP);
    clear_row(ui, st);
    ui.add_space(chrome::BLOCK_GAP);
    import_row(ui, st);
    ui.add_space(chrome::BLOCK_GAP);
    status_row(ui, st, now);
    // `.foot`: .6 rem above.
    ui.add_space(12.0);
    foot_row(ui, st, access, now);
    act
}

fn text_line(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    let r = chrome::row(ui, 0.0, &[chrome::label_item(ui, text, size)]);
    chrome::label(ui, r[0], text, size, color);
}

/// `← Back` and the name.
fn head_row(ui: &mut Ui, st: &mut EditorUi) -> bool {
    let Some(s) = st.session.as_mut() else { return false };
    let w = ui.available_width();
    let back = chrome::button_item(ui, "← Back", 20.0, PAD_BTN, 20.0);
    let mut items = vec![back];
    let named = !s.cfg().derived_name;
    if named {
        items.push(chrome::Item::new(w - back.w - 10.0, back.h));
    }
    let r = chrome::row(ui, 10.0, &items);
    if named {
        let f = chrome::field(
            ui,
            r[1],
            egui::Id::new("pa-c-name"),
            &mut st.name_text,
            "char name",
            20.0,
            PAD_BTN,
            32,
        );
        if f.changed() {
            // sanitizeName on every keystroke; the field shows the cleaned value.
            st.name_text = s.set_name(&st.name_text);
        }
    }
    chrome::button(ui, r[0], "← Back", 20.0, false, true).clicked()
}

/// `Size  [16] × [32]  px · max 64×64`.
fn size_row(ui: &mut Ui, st: &mut EditorUi, now: f64) {
    let Some(s) = st.session.as_mut() else { return };
    let num = chrome::Item::new(84.0, 35.0);
    let items = [
        chrome::label_item(ui, "Size", 20.0),
        num,
        chrome::label_item(ui, "×", 20.0),
        num,
        chrome::label_item(ui, "px · max 64×64", 16.0),
    ];
    let r = chrome::row(ui, 10.0, &items);
    chrome::label(ui, r[0], "Size", 20.0, tok::MUTED);
    let pad = Vec2::new(8.0, 6.0);
    let rw = chrome::field(ui, r[1], egui::Id::new("pa-c-w"), &mut st.size_text.0, "", 19.0, pad, 3);
    chrome::label(ui, r[2], "×", 20.0, tok::MUTED);
    let rh = chrome::field(ui, r[3], egui::Id::new("pa-c-h"), &mut st.size_text.1, "", 19.0, pad, 3);
    chrome::label(ui, r[4], "px · max 64×64", 16.0, tok::MUTED);
    // Commit on `change` (Enter or blur), not per keystroke.
    if rw.lost_focus() || rh.lost_focus() {
        match s.commit_size(&st.size_text.0, &st.size_text.1) {
            Ok(_) => {}
            Err(e) => st.status = Some((e, now, true)),
        }
        st.size_text = (s.w.to_string(), s.h.to_string());
    }
}

/// A pet's spawn row and behaviour row. True when something was drawn.
fn pet_config_rows(ui: &mut Ui, st: &mut EditorUi) -> bool {
    let Some(s) = st.session.as_mut() else { return false };
    let Some(cfg) = s.pet_config else { return false };
    let (chase_label, flee_label) = super::model::pet_relation_labels(s.pet_kind());
    let mut active = cfg.active;
    let mut b: PetBehaviors = cfg.behaviors;
    let mut changed = false;
    let num = chrome::Item::new(84.0, 35.0);
    let items = [
        chrome::check_item(ui, "Active"),
        chrome::label_item(ui, "every", 20.0),
        num,
        chrome::label_item(ui, "–", 20.0),
        num,
        chrome::label_item(ui, "s · max", 20.0),
        num,
    ];
    let r = chrome::row(ui, 10.0, &items);
    changed |= chrome::check(ui, r[0], "Active", &mut active);
    chrome::label(ui, r[1], "every", 20.0, tok::MUTED);
    let pad = Vec2::new(8.0, 6.0);
    for (k, idx) in [(2, 0usize), (4, 1), (6, 2)] {
        let t = match idx {
            0 => &mut st.pet_text.0,
            1 => &mut st.pet_text.1,
            _ => &mut st.pet_text.2,
        };
        changed |= chrome::field(ui, r[k], egui::Id::new(("pa-c-spawn", idx)), t, "", 19.0, pad, 4).lost_focus();
    }
    chrome::label(ui, r[3], "–", 20.0, tok::MUTED);
    chrome::label(ui, r[5], "s · max", 20.0, tok::MUTED);
    ui.add_space(chrome::BLOCK_GAP);
    let mut names: Vec<(&str, bool)> = vec![("Rest", b.rest), ("Feed & drink", b.feed_drink), ("Talk", b.talk)];
    if let Some(l) = &chase_label {
        names.push((l.as_str(), b.chase));
    }
    if let Some(l) = &flee_label {
        names.push((l.as_str(), b.flee));
    }
    let mut items = vec![chrome::label_item(ui, "Behavior", 20.0)];
    items.extend(names.iter().map(|(n, _)| chrome::check_item(ui, n)));
    let r = chrome::row(ui, 10.0, &items);
    chrome::label(ui, r[0], "Behavior", 20.0, tok::MUTED);
    let mut vals: Vec<bool> = names.iter().map(|n| n.1).collect();
    for (k, (n, _)) in names.iter().enumerate() {
        changed |= chrome::check(ui, r[k + 1], n, &mut vals[k]);
    }
    let mut it = vals.into_iter();
    b.rest = it.next().unwrap_or(b.rest);
    b.feed_drink = it.next().unwrap_or(b.feed_drink);
    b.talk = it.next().unwrap_or(b.talk);
    if chase_label.is_some() {
        b.chase = it.next().unwrap_or(b.chase);
    }
    if flee_label.is_some() {
        b.flee = it.next().unwrap_or(b.flee);
    }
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
    true
}

/// The four direction tabs.
fn dirs_row(ui: &mut Ui, st: &mut EditorUi) {
    let Some(s) = st.session.as_mut() else { return };
    let items: Vec<chrome::Item> = Dir::ALL
        .iter()
        .map(|d| chrome::button_item(ui, d.label(), 20.0, PAD_TAB, 20.0))
        .collect();
    let r = chrome::row(ui, 10.0, &items);
    for (d, rect) in Dir::ALL.iter().zip(r) {
        if chrome::button(ui, rect, d.label(), 20.0, s.dir == *d, true).clicked() {
            s.set_dir(*d);
        }
    }
}

/// The preview box, its animation select and the note.
fn preview_row(ui: &mut Ui, st: &mut EditorUi, tex: &Textures, now: f64) {
    let Some(s) = st.session.as_mut() else { return };
    let options = s.pose_options();
    if s.preview_restarts != st.preview_seen {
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
    // `.prevbox`: 5 rem of picture (`height: 100%`, width follows), 4 px padding, 2 px border, at
    // least 3 rem wide inside.
    let canvas_h = 5.0 * tok::REM;
    let canvas_w = canvas_h * s.w as f32 / s.h.max(1) as f32;
    let box_w = canvas_w.max(3.0 * tok::REM) + 2.0 * (4.0 + tok::BORDER_W);
    let box_h = canvas_h + 2.0 * (4.0 + tok::BORDER_W);
    let sel_w = options
        .iter()
        .map(|(_, l)| chrome::tw(ui, l, 20.0))
        .fold(0.0, f32::max)
        + 2.0 * 14.0
        + 20.0;
    let items = [
        chrome::Item::new(box_w, box_h),
        chrome::label_item(ui, "Preview", 20.0),
        chrome::Item::new(sel_w, 42.0),
        chrome::label_item(ui, "· current direction", 16.0),
    ];
    let r = chrome::row(ui, 10.0, &items);
    let p = ui.painter().clone();
    let bx = r[0];
    chrome::checker_box(&p, bx, 0.6 * tok::REM / 2.0, tok::BUTTON_RADIUS as f32, SURFACE);
    if let Some(f) = frame {
        let rect = Rect::from_min_size(
            Pos2::new(bx.center().x - canvas_w / 2.0, bx.bottom() - tok::BORDER_W - 4.0 - canvas_h),
            Vec2::new(canvas_w, canvas_h),
        );
        super::gfx::paint_frame_nudged(ui, tex, &f, rect);
    }
    chrome::label(ui, r[1], "Preview", 20.0, tok::MUTED);
    let shown = options
        .iter()
        .find(|o| o.0 == s.preview_pose)
        .map(|o| o.1.clone())
        .unwrap_or_default();
    let opts: Vec<(String, String)> = options.iter().map(|(n, l)| (n.clone(), l.clone())).collect();
    if let Some(pose) = chrome::select(ui, r[2], egui::Id::new("pa-c-pose"), &shown, &opts) {
        s.set_preview_pose(&pose);
        st.preview_seen = s.preview_restarts;
        st.preview_idx = 0;
        st.preview_last = now;
    }
    chrome::label(ui, r[3], "· current direction", 16.0, tok::MUTED);
}

/// The frame strip: a boxed thumbnail and its name under it, per frame.
fn strip(ui: &mut Ui, st: &mut EditorUi, tex: &Textures) {
    let Some(s) = st.session.as_mut() else { return };
    let sc = (56.0 / s.h as f32).round().clamp(1.0, 3.0);
    let (cw, ch) = (s.w as f32 * sc + 2.0 * tok::BORDER_W, s.h as f32 * sc + 2.0 * tok::BORDER_W);
    let n = s.frames_in(s.dir);
    let labels: Vec<String> = (0..n).map(|i| frame_label_for(&s.spec, i, s.cfg().tracks)).collect();
    let items: Vec<chrome::Item> = labels
        .iter()
        .map(|l| chrome::Item::new(cw.max(chrome::tw(ui, l, 15.0)), ch + 3.0 + 15.0))
        .collect();
    let r = chrome::row(ui, 0.35 * tok::REM, &items);
    for (i, rect) in r.into_iter().enumerate() {
        let Some(f) = s.dir_frame(s.dir, i) else { continue };
        let cbox = Rect::from_min_size(Pos2::new(rect.center().x - cw / 2.0, rect.top()), Vec2::new(cw, ch));
        let p = ui.painter();
        p.rect_filled(cbox, 0.0, tok::DEEP_INSET);
        super::gfx::paint_frame_nudged(ui, tex, &f, cbox.shrink(tok::BORDER_W));
        p.rect_stroke(cbox, 0.0, Stroke::new(tok::BORDER_W, tok::BORDER), egui::StrokeKind::Inside);
        if i == s.frame {
            p.rect_stroke(cbox.expand(2.0), 0.0, Stroke::new(2.0, tok::PRIMARY_TOP), egui::StrokeKind::Inside);
        }
        let lw = chrome::tw(ui, &labels[i], 15.0);
        let lr = Rect::from_min_size(
            Pos2::new(rect.center().x - lw / 2.0, cbox.bottom() + 3.0),
            Vec2::new(lw, 15.0),
        );
        chrome::label(ui, lr, &labels[i], 15.0, tok::MUTED);
        if ui.interact(rect, egui::Id::new(("pa-c-frame", i)), Sense::click()).clicked() {
            s.frame = i;
        }
    }
}

/// The colour, the four tools, paste and the onion switch.
fn tools_row(ui: &mut Ui, st: &mut EditorUi, now: f64) {
    let Some(s) = st.session.as_mut() else { return };
    let mut status = None;
    // The glyph of each tool comes from a fallback face whose line is taller than the type: the
    // box heights are the original's.
    let tools: [(Tool, &str, f32); 4] = [
        (Tool::Paint, "✏ Paint", 24.0),
        (Tool::Erase, "⌫ Erase", 24.0),
        (Tool::Pick, "⦿ Pick", 29.0),
        (Tool::Select, "⬚", 24.0),
    ];
    let mut items = vec![chrome::Item::new(2.6 * tok::REM, 2.0 * tok::REM)];
    items.extend(tools.iter().map(|(_, l, line)| chrome::button_item(ui, l, 20.0, PAD_BTN, *line)));
    items.push(chrome::button_item(ui, "⎘", 20.0, PAD_BTN, 20.0));
    items.push(chrome::check_item_sized(ui, "Onion", 14.0).right());
    let r = chrome::row(ui, 10.0, &items);
    // The colour input.
    let mut rgb = [s.color[0], s.color[1], s.color[2]];
    if chrome::color_input(ui, r[0], &mut rgb) {
        s.color = [rgb[0], rgb[1], rgb[2], 255];
        s.tool = Tool::Paint;
    }
    for (k, (tool, label, _)) in tools.iter().enumerate() {
        if chrome::button_dy(ui, r[k + 1], label, 20.0, s.tool == *tool, true, 1.0).clicked() {
            s.tool = *tool;
        }
    }
    if chrome::button(ui, r[5], "⎘", 20.0, false, true)
        .on_hover_text("Paste the copied region here")
        .clicked()
    {
        status = Some(s.paste());
    }
    chrome::check_sized_dy(ui, r[6], "Onion", &mut s.onion, 14.0, tok::TEXT, 1.0, 2.0);
    if let Some(m) = status {
        st.say(now, m);
    }
}

/// The big paint canvas.
fn paint_canvas(ui: &mut Ui, st: &mut EditorUi, tex: &Textures, now: f64) {
    let Some(s) = st.session.as_mut() else { return };
    let (w, h) = (s.w as f32, s.h as f32);
    // `paintCell()`.
    let cell = (340.0 / w).floor().min((460.0 / h).floor()).clamp(2.0, 13.0);
    let size = Vec2::new(w * cell + 2.0 * tok::BORDER_W, h * cell + 2.0 * tok::BORDER_W);
    let r = chrome::row(ui, 10.0, &[chrome::Item::new(size.x, size.y)]);
    let outer = r[0];
    let resp = ui.interact(outer, egui::Id::new("pa-paint"), Sense::click_and_drag());
    let rect = outer.shrink(tok::BORDER_W);
    let painter = ui.painter().clone();
    // The ground is chequered in 1 rem tiles from the padding box and runs under the border.
    chrome::checker_box(&painter, outer, 0.5 * tok::REM, 0.0, SURFACE);
    let painter = painter.with_clip_rect(rect);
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
    // A 1 px line at rgba(255,255,255,.06) on a whole coordinate covers half of each neighbouring
    // pixel column, so it lands as two columns at half the alpha.
    let grid = Color32::from_rgba_unmultiplied(255, 255, 255, 8);
    for x in 0..=s.w {
        let px = rect.left() + x as f32 * cell;
        for dx in [-1.0, 0.0] {
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(px + dx, rect.top()), Vec2::new(1.0, rect.height())),
                0.0,
                grid,
            );
        }
    }
    for y in 0..=s.h {
        let py = rect.top() + y as f32 * cell;
        for dy in [-1.0, 0.0] {
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(rect.left(), py + dy), Vec2::new(rect.width(), 1.0)),
                0.0,
                grid,
            );
        }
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

/// The per-track frame counts and playback order, then one `＋ <Label> track` per missing track.
fn tracks(ui: &mut Ui, st: &mut EditorUi, now: f64) {
    let Some(s) = st.session.as_mut() else { return };
    let defs = s.cfg().tracks;
    let slots = spec_slots(&s.spec, defs);
    let mut status = None;
    let x0 = ui.cursor().min.x;
    let w = ui.available_width();
    for (k, d) in defs.iter().enumerate() {
        if k > 0 {
            ui.add_space(0.3 * tok::REM);
        }
        match slots.iter().find(|sl| sl.name == d.name) {
            None => {
                let label = format!("＋ {} track", d.label);
                let it = chrome::button_item(ui, &label, 18.0, PAD_SMALL, 18.0);
                let r = chrome::row(ui, 0.0, &[it]);
                if chrome::button(ui, r[0], &label, 18.0, false, true).clicked()
                    && let Err(e) = s.add_track_frame(d.name)
                {
                    status = Some(e);
                }
            }
            Some(sl) => {
                // `.trackrow`: 38 px (the minus sign's line is taller than the type), items centred.
                let (row, _) = ui.allocate_exact_size(Vec2::new(w, 38.0), Sense::hover());
                let top = row.top();
                chrome::label(ui, Rect::from_min_size(Pos2::new(x0, top), Vec2::new(100.0, 38.0)), d.label, 19.0, Color32::from_rgb(0xd7, 0xd9, 0xda));
                let minus = Rect::from_min_size(Pos2::new(x0 + 108.0, top), Vec2::new(34.8, 38.0));
                if chrome::button(ui, minus, "−", 18.0, false, sl.count > d.min as usize).clicked() && sl.count > d.min as usize {
                    s.remove_track_frame(d.name);
                }
                let count = format!("{}f", sl.count);
                let cw = chrome::tw(ui, &count, 19.0);
                chrome::label(
                    ui,
                    Rect::from_min_size(Pos2::new(x0 + 150.8 + (32.0 - cw) / 2.0, top), Vec2::new(cw, 38.0)),
                    &count,
                    19.0,
                    tok::MUTED,
                );
                let plus = Rect::from_min_size(Pos2::new(x0 + 190.8, top + 3.0), Vec2::new(30.8, 32.0));
                let can_add = sl.count < MAX_TRACK_FRAMES as usize;
                if chrome::button(ui, plus, "+", 18.0, false, can_add).clicked()
                    && can_add
                    && let Err(e) = s.add_track_frame(d.name)
                {
                    status = Some(e);
                }
                let label = if sl.play == crate::shared::Play::PingPong {
                    "⇄ ping-pong"
                } else {
                    "→ loop"
                };
                let it = chrome::button_item(ui, label, 18.0, PAD_SMALL, 18.0);
                let play = Rect::from_min_size(Pos2::new(x0 + w - it.w, top + 3.0), Vec2::new(it.w, it.h));
                if chrome::button(ui, play, label, 18.0, false, true)
                    .on_hover_text("Toggle playback order")
                    .clicked()
                {
                    s.toggle_track_play(d.name);
                }
            }
        }
    }
    if let Some(e) = status {
        st.err(now, e);
    }
}

fn clear_row(ui: &mut Ui, st: &mut EditorUi) {
    let Some(s) = st.session.as_mut() else { return };
    let it = chrome::button_item(ui, "Clear current frame", 20.0, PAD_BTN, 20.0);
    let r = chrome::row(ui, 10.0, &[it]);
    if chrome::button(ui, r[0], "Clear current frame", 20.0, false, true).clicked() {
        s.clear_current_frame();
    }
}

/// `⇪ Import frames…` and `⇩ Import character…`.
fn import_row(ui: &mut Ui, st: &mut EditorUi) {
    let a = "⇪ Import frames…";
    let b = "⇩ Import character…";
    let items = [
        chrome::button_item(ui, a, 20.0, PAD_BTN, 20.0),
        chrome::button_item(ui, b, 20.0, PAD_BTN, 20.0),
    ];
    let r = chrome::row(ui, 10.0, &items);
    if chrome::button(ui, r[0], a, 20.0, false, true)
        .on_hover_text("Pick individual frames out of a PNG sprite sheet")
        .clicked()
    {
        st.import.open = !st.import.open;
    }
    if chrome::button(ui, r[1], b, 20.0, false, true)
        .on_hover_text("Replace this character from an Export: select the .png and its .json manifest together")
        .clicked()
        && st.pick_char.is_none()
    {
        st.pick_char = Some(files::pick(Accept::PngAndJson, true));
    }
}

/// The status line: right-aligned, `.9rem`, green and fading (refusals stay up: they need reading).
fn status_row(ui: &mut Ui, st: &mut EditorUi, now: f64) {
    let r = chrome::row(ui, 0.0, &[chrome::Item::new(ui.available_width(), 18.0)])[0];
    let (text, color) = if st.save.is_some() {
        ("Saving…".to_owned(), tok::MUTED)
    } else if let Some((text, at, err)) = st.status.clone() {
        let age = now - at;
        let alpha = if err || age < STATUS_MS {
            1.0
        } else {
            (1.0 - (age - STATUS_MS) / 0.4).max(0.0)
        };
        let c = if err { STATUS_ERR } else { STATUS_OK };
        (text, c.gamma_multiply(alpha as f32))
    } else {
        return;
    };
    let w = chrome::tw(ui, &text, 18.0);
    chrome::label(ui, Rect::from_min_size(Pos2::new(r.right() - w, r.top()), Vec2::new(w, 18.0)), &text, 18.0, color);
}

/// `Save` and `Export`, side by side.
fn foot_row(ui: &mut Ui, st: &mut EditorUi, access: &ServerAccess, now: f64) {
    let Some(s) = st.session.as_mut() else { return };
    let half = (ui.available_width() - 10.0) / 2.0;
    let r = chrome::row(ui, 10.0, &[chrome::Item::new(half, 48.0), chrome::Item::new(half, 48.0)]);
    let mut status: Option<(String, bool)> = None;
    let can = s.can_save();
    let resp = chrome::button(ui, r[0], "Save", 20.0, true, can);
    let resp = if can { resp } else { resp.on_hover_text(EditSession::SAVE_DISABLED_TIP) };
    if resp.clicked() && can {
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
    if chrome::button(ui, r[1], "Export", 20.0, false, true)
        .on_hover_text("Download a PNG sheet to add to the repo")
        .clicked()
    {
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
    if let Some((m, e)) = status {
        if e { st.err(now, m) } else { st.say(now, m) }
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

/// `#pa-c-import`: the frame importer, docked at the left. 600 px wide (max 30 rem), 18 px of
/// padding, rows `.45 rem` apart.
fn import_panel(ctx: &egui::Context, st: &mut EditorUi, now: f64) {
    if !st.import.open || st.session.is_none() {
        return;
    }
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
    let mut close = false;
    let screen = ctx.content_rect();
    const GAP: f32 = 9.0;
    chrome::side_panel(
        ctx,
        "pa-editor-import",
        egui::Align2::LEFT_TOP,
        Vec2::new(0.5 * tok::REM, 3.4 * tok::REM),
        30.0 * tok::REM,
        (screen.height() - 4.0 * tok::REM).max(120.0),
        27.0,
        |ui| {
            // The first row: the title, the target in link blue, the close button.
            let title_w = chrome::tw(ui, "Import from PNG", 22.0) + 1.0;
            let close_it = chrome::Item::new(chrome::tw(ui, "✕", 19.0) + 28.0, 40.0).ml(8.0);
            let items = [
                chrome::Item::new(title_w, 22.0),
                chrome::label_item(ui, &target, 18.0).right(),
                close_it,
            ];
            let r = chrome::row(ui, 8.0, &items);
            kit::paint_bold(
                ui.painter(),
                r[0].left(),
                r[0].center().y,
                "Import from PNG",
                &chrome::font(22.0),
                tok::TEXT_BRIGHT,
            );
            chrome::label(ui, r[1], &target, 18.0, tok::LINK);
            if chrome::button(ui, r[2], "✕", 19.0, false, true).clicked() {
                close = true;
            }
            ui.add_space(GAP);
            // Load and zoom.
            let items = [
                chrome::button_item(ui, "Load PNG…", 19.0, Vec2::new(12.0, 7.0), 19.0),
                chrome::label_item(ui, "zoom", 19.0),
                chrome::Item::new(39.4, 44.0),
                chrome::Item::new(35.1, 37.0),
            ];
            let r = chrome::row(ui, 8.0, &items);
            if chrome::button(ui, r[0], "Load PNG…", 19.0, false, true).clicked() && st.import.pick.is_none() {
                st.import.pick = Some(files::pick(Accept::Png, false));
            }
            chrome::label(ui, r[1], "zoom", 19.0, tok::MUTED);
            if chrome::button(ui, r[2], "−", 19.0, false, true).clicked() {
                st.import.grid.scale = (st.import.grid.scale - 1).max(1);
            }
            if chrome::button(ui, r[3], "＋", 19.0, false, true).clicked() {
                st.import.grid.scale = (st.import.grid.scale + 1).min(16);
            }
            ui.add_space(GAP);
            // The grid: cell, offset, gap.
            let bounds = [(1, 128), (1, 128), (0, 4096), (0, 4096), (0, 256), (0, 256)];
            let input = chrome::Item::new(76.0, 32.0);
            let times = chrome::Item::new(chrome::tw(ui, "×", 19.0), 19.0);
            let items = [
                chrome::label_item(ui, "cell", 19.0),
                input,
                times,
                input,
                chrome::label_item(ui, "off", 19.0),
                input,
                input,
                chrome::label_item(ui, "gap", 19.0),
                input,
                input,
            ];
            let r = chrome::row(ui, 8.0, &items);
            chrome::label(ui, r[0], "cell", 19.0, tok::MUTED);
            chrome::label(ui, r[2], "×", 19.0, tok::TEXT);
            chrome::label(ui, r[4], "off", 19.0, tok::MUTED);
            chrome::label(ui, r[7], "gap", 19.0, tok::MUTED);
            let mut changed = false;
            for (i, k) in [1usize, 3, 5, 6, 8, 9].into_iter().enumerate() {
                changed |= chrome::field(
                    ui,
                    r[k],
                    egui::Id::new(("pa-imp", i)),
                    &mut st.import.texts[i],
                    "",
                    18.0,
                    Vec2::new(6.0, 5.0),
                    5,
                )
                .changed();
            }
            if changed {
                let v: Vec<i32> = (0..6)
                    .map(|i| ImportGrid::parse_input(&st.import.texts[i], bounds[i].0, bounds[i].1))
                    .collect();
                let g = &mut st.import.grid;
                (g.cw, g.ch, g.ox, g.oy, g.gx, g.gy) = (v[0], v[1], v[2], v[3], v[4], v[5]);
                st.import.hover = None;
            }
            ui.add_space(GAP);
            // `.canvaswrap`: a 2 px border round the picture, scrolling beyond 62 vh.
            let g = st.import.grid;
            let scale = g.scale as f32;
            let (iw, ih) = st
                .import
                .image
                .as_ref()
                .map_or((0.0, 0.0), |i| (i.width as f32 * scale, i.height as f32 * scale));
            let wrap_h = (ih + 2.0 * tok::BORDER_W).min(0.62 * screen.height());
            let (wrap, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), wrap_h), Sense::hover());
            chrome::checker_box(ui.painter(), wrap, 0.5 * tok::REM, 0.0, SURFACE);
            if let Some(img) = st.import.image.as_ref() {
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(wrap.shrink(tok::BORDER_W))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                egui::ScrollArea::both()
                    .id_salt("pa-imp-wrap")
                    .auto_shrink([false, false])
                    .show(&mut child, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(iw, ih), Sense::click());
                        let frame = Frame::from_image(img, 0, 0, img.width as usize, img.height as usize);
                        paint_frame(ui, &Textures::of(ui.ctx()), &frame, rect, Color32::WHITE);
                        let line = Color32::from_rgba_unmultiplied(122, 196, 255, 128);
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
                                ui.painter()
                                    .rect_stroke(cr, 0.0, Stroke::new(1.0, line), egui::StrokeKind::Inside);
                                if st.import.hover == Some((c, r)) {
                                    ui.painter()
                                        .rect_filled(cr, 0.0, Color32::from_rgba_unmultiplied(47, 102, 176, 89));
                                    ui.painter()
                                        .rect_stroke(cr, 0.0, Stroke::new(2.0, tok::PRIMARY_TOP), egui::StrokeKind::Inside);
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
            }
            ui.add_space(8.0);
            let hint = "Pick a frame on the right, then click a cell here to drop it in (scaled to the frame size if it differs).";
            let hw = ui.available_width();
            let (hr, _) = ui.allocate_exact_size(Vec2::new(hw, 16.0), Sense::hover());
            chrome::label(ui, hr, hint, 16.0, tok::DIM);
        },
    );
    if let (Some((c, r)), Some(img), Some(s)) = (clicked, st.import.image.clone(), st.session.as_mut()) {
        let msg = import::import_cell(s, &img, &st.import.grid, c, r);
        st.say(now, msg);
    }
    if close {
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
