//! The edit model (EDITORS-33..39, `client/src/editor/CharacterEditor.ts`): templates, categories,
//! track presets, normalisation, resize, track edits, painting, the left row, the save header and
//! the export manifest. Everything here is a pure function of the session; the egui view in
//! [`crate::editor`] only calls it.
//!
//! Each function names the TypeScript it ports. Fixture-tested against the original in
//! `tests/model_fixtures.rs` (`native/oracle/pa-editor/gen.mts` slices the TS functions out of
//! `CharacterEditor.ts` and runs them as written).

use pa_media::RgbaImage;
use pa_shared::enums::PetKind;
use pa_shared::spec::{
    CharacterSpec, MAX_SHEET_CELLS, PetConfig, Play, Track, resolve_pet_config, spec_frame_count,
};
use serde::Serialize;
use serde_json::Value;

use crate::Category;
use crate::sprite::{
    Frame, PixelRect, Px, clipboard, copy_region, paste_region, rect_from_corners,
};

/// `MAX_DIM`: the largest frame dimension.
pub const MAX_DIM: u32 = 64;
/// `MAX_TRACK_FRAMES`: the UI cap on frames per track.
pub const MAX_TRACK_FRAMES: u32 = 12;
/// `MAX_FRAMES`: the server's cap on frames per direction.
pub const MAX_FRAMES: u32 = 64;
/// The name field's maximum.
pub const MAX_NAME: usize = 32;

/// A direction row (`Dir`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Dir {
    /// Front.
    #[default]
    Down,
    /// Back.
    Up,
    /// Right.
    Right,
    /// Left.
    Left,
}

impl Dir {
    /// `DIRS`, in sheet order.
    pub const ALL: [Dir; 4] = [Dir::Down, Dir::Up, Dir::Right, Dir::Left];

    /// The TS key (`down`, `up`, `right`, `left`).
    pub fn key(self) -> &'static str {
        match self {
            Dir::Down => "down",
            Dir::Up => "up",
            Dir::Right => "right",
            Dir::Left => "left",
        }
    }

    /// `DIR_LABEL`.
    pub fn label(self) -> &'static str {
        match self {
            Dir::Down => "Front",
            Dir::Up => "Back",
            Dir::Right => "Right",
            Dir::Left => "Left",
        }
    }
}

/// `TrackDef`: a track the editor exposes for a category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackDef {
    /// Track name.
    pub name: &'static str,
    /// Button label.
    pub label: &'static str,
    /// Minimum frames (0 = optional).
    pub min: u32,
    /// Default playback.
    pub play: Play,
    /// Frames used when deriving or creating.
    pub def: u32,
}

/// `AGENT_TRACKS`, in sheet column order.
pub const AGENT_TRACKS: &[TrackDef] = &[
    TrackDef {
        name: "walk",
        label: "Walk",
        min: 1,
        play: Play::PingPong,
        def: 3,
    },
    TrackDef {
        name: "typing",
        label: "Typing",
        min: 1,
        play: Play::Loop,
        def: 2,
    },
    TrackDef {
        name: "reading",
        label: "Reading",
        min: 1,
        play: Play::Loop,
        def: 2,
    },
    TrackDef {
        name: "coffee",
        label: "Coffee",
        min: 0,
        play: Play::Loop,
        def: 2,
    },
    TrackDef {
        name: "idle",
        label: "Idle",
        min: 0,
        play: Play::Loop,
        def: 1,
    },
    TrackDef {
        name: "sit",
        label: "Sit",
        min: 0,
        play: Play::Loop,
        def: 2,
    },
];

/// `PET_TRACKS`, in sheet column order.
pub const PET_TRACKS: &[TrackDef] = &[
    TrackDef {
        name: "walk",
        label: "Walk",
        min: 1,
        play: Play::PingPong,
        def: 3,
    },
    TrackDef {
        name: "sit",
        label: "Sit",
        min: 1,
        play: Play::Loop,
        def: 2,
    },
    TrackDef {
        name: "idle",
        label: "Idle",
        min: 1,
        play: Play::Loop,
        def: 1,
    },
    TrackDef {
        name: "talk",
        label: "Talk",
        min: 0,
        play: Play::Loop,
        def: 2,
    },
    TrackDef {
        name: "drink",
        label: "Drink",
        min: 0,
        play: Play::Loop,
        def: 2,
    },
];

/// `TOLERATED_TRACK_NAMES`.
pub const TOLERATED_TRACK_NAMES: &[&str] = &["sleep"];

/// The host-configured category (`OfficeScene.ts:623-678`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CategoryCfg {
    /// `agent`, `pet` or `me`.
    pub key: &'static str,
    /// `Avatars`, `Pets`, `My Avatar`.
    pub label: &'static str,
    /// The track preset.
    pub tracks: &'static [TrackDef],
    /// Frames in a fresh blank entity.
    pub blank_frames: usize,
    /// New and Copy allowed.
    pub can_create: bool,
    /// Pet spawn config row.
    pub spawn_config: bool,
    /// Name derived from the slot id.
    pub derived_name: bool,
}

impl Category {
    /// The category's configuration (3.7.1).
    pub fn cfg(self) -> CategoryCfg {
        match self {
            Category::Character => CategoryCfg {
                key: "agent",
                label: "Avatars",
                tracks: AGENT_TRACKS,
                blank_frames: 7,
                can_create: true,
                spawn_config: false,
                derived_name: false,
            },
            Category::Pet => CategoryCfg {
                key: "pet",
                label: "Pets",
                tracks: PET_TRACKS,
                blank_frames: 6,
                can_create: false,
                spawn_config: true,
                derived_name: true,
            },
            Category::Avatar => CategoryCfg {
                key: "me",
                label: "My Avatar",
                tracks: AGENT_TRACKS,
                blank_frames: 7,
                can_create: false,
                spawn_config: false,
                derived_name: false,
            },
        }
    }

    /// The category named by its host key.
    pub fn from_key(key: &str) -> Option<Category> {
        [Category::Character, Category::Pet, Category::Avatar]
            .into_iter()
            .find(|c| c.cfg().key == key)
    }
}

/// `sanitizeName`: printable ASCII only, whitespace collapsed, trimmed, at most 32.
pub fn sanitize_name(raw: &str) -> String {
    let kept: String = raw
        .chars()
        .filter(|c| ('\x20'..='\x7e').contains(c))
        .collect();
    let mut out = String::with_capacity(kept.len());
    let mut last_space = false;
    for c in kept.chars() {
        if c == ' ' {
            if !last_space {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(c);
            last_space = false;
        }
    }
    out.trim().chars().take(MAX_NAME).collect()
}

/// `EditorTrackSlot`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// Track name.
    pub name: String,
    /// Label (preset label, else the name).
    pub label: String,
    /// First frame index.
    pub start: usize,
    /// Frames.
    pub count: usize,
    /// Playback.
    pub play: Play,
}

/// `specSlots`: per-track offsets in the spec's track order.
pub fn spec_slots(spec: &CharacterSpec, defs: &[TrackDef]) -> Vec<Slot> {
    let mut off = 0usize;
    spec.tracks
        .iter()
        .map(|t| {
            let label = defs
                .iter()
                .find(|d| d.name == t.name)
                .map_or_else(|| t.name.clone(), |d| d.label.to_owned());
            let s = Slot {
                name: t.name.clone(),
                label,
                start: off,
                count: t.frames as usize,
                play: t.play,
            };
            off += t.frames as usize;
            s
        })
        .collect()
}

/// `frameLabelFor`: `Track N`, else `frame N`.
pub fn frame_label_for(spec: &CharacterSpec, i: usize, defs: &[TrackDef]) -> String {
    for s in spec_slots(spec, defs) {
        if i >= s.start && i < s.start + s.count {
            return format!("{} {}", s.label, i - s.start + 1);
        }
    }
    format!("frame {}", i + 1)
}

/// `deriveSpecTracks`: each preset gets `min(def, remaining)` in order, the last takes all that is
/// left, empty ones are omitted.
pub fn derive_spec_tracks(frame_count: usize, defs: &[TrackDef]) -> Vec<Track> {
    let mut tracks = Vec::new();
    let mut rest = frame_count as i64;
    for (i, d) in defs.iter().enumerate() {
        let is_last = i + 1 == defs.len();
        let want = if is_last {
            rest
        } else {
            (d.def as i64).min(rest).max(0)
        };
        if want > 0 {
            tracks.push(Track {
                name: d.name.to_owned(),
                frames: want as u32,
                play: d.play,
            });
            rest -= want;
        }
    }
    if tracks.is_empty() {
        let first = defs.first();
        tracks.push(Track {
            name: first.map_or("walk", |d| d.name).to_owned(),
            frames: frame_count.max(1) as u32,
            play: first.map_or(Play::PingPong, |d| d.play),
        });
    }
    tracks
}

/// `LoadedCharacterData`'s pixel rows: three directions and an optional left.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Work {
    /// Front frames.
    pub down: Vec<Frame>,
    /// Back frames.
    pub up: Vec<Frame>,
    /// Right frames.
    pub right: Vec<Frame>,
    /// Left frames; absent until edited or saved.
    pub left: Option<Vec<Frame>>,
}

impl Work {
    /// The frames of a direction as stored (`left` is `None` while it is only a mirror).
    pub fn stored(&self, d: Dir) -> Option<&Vec<Frame>> {
        match d {
            Dir::Down => Some(&self.down),
            Dir::Up => Some(&self.up),
            Dir::Right => Some(&self.right),
            Dir::Left => self.left.as_ref(),
        }
    }

    /// The `[down, up, right, left]` JSON the fixtures hash (`left` is `null` when absent).
    pub fn to_json(&self) -> Value {
        let rows = |v: &[Frame]| Value::Array(v.iter().map(rows_json).collect());
        Value::Array(vec![
            rows(&self.down),
            rows(&self.up),
            rows(&self.right),
            self.left.as_deref().map_or(Value::Null, rows),
        ])
    }
}

fn rows_json(f: &Frame) -> Value {
    Value::Array(
        f.to_rows()
            .into_iter()
            .map(|r| Value::Array(r.into_iter().map(Value::String).collect()))
            .collect(),
    )
}

/// A template as the editor opens it (`CharacterTemplate` with pixels).
#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    /// Asset id (`char_3`, `dog_0`, `pa:alice`).
    pub id: String,
    /// Display name as stored.
    pub name: Option<String>,
    /// The spec as stored, unnormalised.
    pub spec: Option<CharacterSpec>,
    /// The pet config as stored (raw JSON), resolved on load.
    pub pet_config: Option<Value>,
    /// The pixels.
    pub work: Work,
}

/// What a previous session leaves for the next one: the TS editor's `W`, `H`, `frame`, `dir` and
/// preview pose are fields of the one editor object, so they carry over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Carry {
    /// Frame width.
    pub w: u32,
    /// Frame height.
    pub h: u32,
    /// Selected frame.
    pub frame: usize,
    /// Selected direction.
    pub dir: Dir,
    /// Preview pose.
    pub pose: String,
}

impl Default for Carry {
    fn default() -> Self {
        Carry {
            w: 16,
            h: 32,
            frame: 0,
            dir: Dir::Down,
            pose: "walk".into(),
        }
    }
}

/// The paint tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// Paint.
    #[default]
    Paint,
    /// Erase.
    Erase,
    /// Pick a colour.
    Pick,
    /// Marquee select (copies on pointer-up).
    Select,
}

/// The default paint colour.
pub const DEFAULT_COLOR: Px = [0xe0, 0xb4, 0x8c, 255];

/// One edit session.
#[derive(Debug, Clone, PartialEq)]
pub struct EditSession {
    /// Category.
    pub category: Category,
    /// Asset id (`char_<n>`, `dog_0`, `pa:<user>`).
    pub id: String,
    /// Name; `None` while empty.
    pub name: Option<String>,
    /// Frame width.
    pub w: u32,
    /// Frame height.
    pub h: u32,
    /// The pixels.
    pub work: Work,
    /// The normalised spec.
    pub spec: CharacterSpec,
    /// Pet config (pets only).
    pub pet_config: Option<PetConfig>,
    /// Unsaved changes.
    pub dirty: bool,
    /// Selected frame.
    pub frame: usize,
    /// Selected direction.
    pub dir: Dir,
    /// The marquee.
    pub selection: Option<PixelRect>,
    /// Paint colour.
    pub color: Px,
    /// Active tool.
    pub tool: Tool,
    /// Onion skin.
    pub onion: bool,
    /// The previewed pose.
    pub preview_pose: String,
    /// How many times the preview restarted (index back to 0).
    pub preview_restarts: u32,
}

impl EditSession {
    /// Loads a template: deep clone, geometry from `down[1] ?? down[0]`, normalise (`loadChar`,
    /// `afterLoad`).
    pub fn from_template(category: Category, tpl: &Template, carry: &Carry) -> EditSession {
        let mut s = EditSession::bare(category, &tpl.id, carry);
        s.work = tpl.work.clone();
        s.name = tpl.name.clone().filter(|n| !n.is_empty());
        if let Some(sp) = &tpl.spec {
            s.spec = sp.clone();
        }
        s.pet_config = tpl.pet_config.as_ref().map(|v| resolve_pet_config(Some(v)));
        s.after_load();
        s
    }

    /// `createNew(null)`: 16x32, `blankFrames` empty frames in down, up and right.
    pub fn blank(category: Category, id: &str, carry: &Carry) -> EditSession {
        let mut c = carry.clone();
        c.w = 16;
        c.h = 32;
        let mut s = EditSession::bare(category, id, &c);
        let blank = || vec![Frame::empty(16, 32); category.cfg().blank_frames];
        s.work = Work {
            down: blank(),
            up: blank(),
            right: blank(),
            left: None,
        };
        s.name = None;
        s.after_load();
        s
    }

    /// `createNew(src)`: a deep clone of `src` under a new id, name cleared (then re-derived for
    /// a derived-name category).
    pub fn copy_of(category: Category, id: &str, src: &Template, carry: &Carry) -> EditSession {
        let mut tpl = src.clone();
        tpl.id = id.to_owned();
        tpl.name = None;
        EditSession::from_template(category, &tpl, carry)
    }

    fn bare(category: Category, id: &str, carry: &Carry) -> EditSession {
        EditSession {
            category,
            id: id.to_owned(),
            name: None,
            w: carry.w,
            h: carry.h,
            work: Work::default(),
            spec: CharacterSpec {
                frame_w: carry.w,
                frame_h: carry.h,
                tracks: Vec::new(),
            },
            pet_config: None,
            dirty: false,
            frame: carry.frame,
            dir: carry.dir,
            selection: None,
            color: DEFAULT_COLOR,
            tool: Tool::Paint,
            onion: true,
            preview_pose: carry.pose.clone(),
            preview_restarts: 0,
        }
    }

    /// What the next session inherits (`W`, `H`, `frame`, `dir` and the pose live on the editor).
    pub fn carry(&self) -> Carry {
        Carry {
            w: self.w,
            h: self.h,
            frame: self.frame,
            dir: self.dir,
            pose: self.preview_pose.clone(),
        }
    }

    /// The category's configuration.
    pub fn cfg(&self) -> CategoryCfg {
        self.category.cfg()
    }

    fn defs(&self) -> &'static [TrackDef] {
        self.cfg().tracks
    }

    /// `afterLoad`.
    fn after_load(&mut self) {
        let f0 = self.work.down.get(1).or_else(|| self.work.down.first());
        if let Some(f0) = f0 {
            self.h = f0.h as u32;
            self.w = if f0.h == 0 { 16 } else { f0.w as u32 };
        }
        self.ensure_spec();
        if self.cfg().spawn_config {
            // `resolvePetConfig(work.petConfig)`: absent or not an object gives the defaults.
            if self.pet_config.is_none() {
                self.pet_config = Some(resolve_pet_config(None));
            }
        } else {
            self.pet_config = None;
        }
        if self.cfg().derived_name {
            let n = pa_shared::js::trim(self.name.as_deref().unwrap_or(""));
            self.name = Some(if n.is_empty() {
                self.id.clone()
            } else {
                n.to_owned()
            });
        }
        let len = self.dir_len(self.dir);
        self.frame = self.frame.min(len.saturating_sub(1));
        self.selection = None;
        self.dirty = false;
    }

    /// `ensureSpec`: the stored spec is kept verbatim iff its frame count equals `down.length`,
    /// every track is in the preset (or tolerated) and there is at least one; otherwise the tracks
    /// are derived. The frame is set to `W x H` either way.
    pub fn ensure_spec(&mut self) {
        let fc = self.work.down.len();
        let usable = !self.spec.tracks.is_empty()
            && spec_frame_count(&self.spec) as usize == fc
            && self.spec.tracks.iter().all(|t| {
                self.defs().iter().any(|d| d.name == t.name)
                    || TOLERATED_TRACK_NAMES.contains(&t.name.as_str())
            });
        let tracks = if usable {
            self.spec.tracks.clone()
        } else {
            derive_spec_tracks(fc, self.defs())
        };
        self.spec = CharacterSpec {
            frame_w: self.w,
            frame_h: self.h,
            tracks,
        };
    }

    /// `baseLen`: the canonical frame count.
    pub fn base_len(&self) -> usize {
        self.work.down.len()
    }

    /// `sheetCells(frames, w, h)`: the payload bound's number, always counted as four rows.
    pub fn sheet_cells_for(&self, frames: usize, w: u32, h: u32) -> u64 {
        let rows = 3 + u64::from(self.work.left.is_some());
        frames as u64 * u64::from(w) * u64::from(h) * rows.max(4)
    }

    /// `sheetCells()` at the current size.
    pub fn sheet_cells(&self) -> u64 {
        self.sheet_cells_for(self.base_len(), self.w, self.h)
    }

    /// `resizeWork`. On refusal the status text is returned and nothing changes; on success the
    /// caller's `onSize` sets dirty, which this does too.
    pub fn resize(&mut self, w: u32, h: u32) -> Result<(), String> {
        if self.sheet_cells_for(self.base_len(), w, h) > u64::from(MAX_SHEET_CELLS) {
            return Err(format!(
                "{w}×{h} across {} frames is more pixels than one sheet may hold",
                self.base_len()
            ));
        }
        let rs = |v: &mut Vec<Frame>| {
            *v = v
                .iter()
                .map(|f| f.resized(w as usize, h as usize))
                .collect();
        };
        rs(&mut self.work.down);
        rs(&mut self.work.up);
        rs(&mut self.work.right);
        if let Some(l) = self.work.left.as_mut() {
            rs(l);
        }
        self.w = w;
        self.h = h;
        self.spec.frame_w = w;
        self.spec.frame_h = h;
        self.selection = None;
        self.dirty = true;
        Ok(())
    }

    /// The size inputs' commit (`onSize`): each clamped to 1..64 with `Number(v) || current`.
    /// `None` when nothing changes. Returns the refusal status on `Err`.
    pub fn commit_size(&mut self, w_text: &str, h_text: &str) -> Result<bool, String> {
        let conv = |t: &str, cur: u32| -> u32 {
            let n = pa_shared::js::string_to_number(t);
            let n = if pa_shared::js::num_truthy(n) {
                n
            } else {
                f64::from(cur)
            };
            let r = pa_shared::js::math_round(n);
            if r.is_nan() {
                return cur.clamp(1, MAX_DIM);
            }
            r.clamp(1.0, f64::from(MAX_DIM)) as u32
        };
        let w = conv(w_text, self.w);
        let h = conv(h_text, self.h);
        if w == self.w && h == self.h {
            return Ok(false);
        }
        self.resize(w, h).map(|()| true)
    }

    fn insert_frame_at(&mut self, i: usize) {
        let e = Frame::empty(self.w as usize, self.h as usize);
        for v in [&mut self.work.down, &mut self.work.up, &mut self.work.right] {
            let at = i.min(v.len());
            v.insert(at, e.clone());
        }
        if let Some(l) = self.work.left.as_mut() {
            let at = i.min(l.len());
            l.insert(at, e);
        }
    }

    fn remove_frame_at(&mut self, i: usize) {
        for v in [&mut self.work.down, &mut self.work.up, &mut self.work.right] {
            if i < v.len() {
                v.remove(i);
            }
        }
        if let Some(l) = self.work.left.as_mut()
            && i < l.len()
        {
            l.remove(i);
        }
    }

    /// `addTrackFrame`. `Ok(true)` changed, `Ok(false)` a silent refusal, `Err` a status text.
    pub fn add_track_frame(&mut self, name: &str) -> Result<bool, String> {
        let defs = self.defs();
        if self.work.down.len() >= defs.len() * MAX_TRACK_FRAMES as usize {
            return Ok(false);
        }
        if self.sheet_cells_for(self.base_len() + 1, self.w, self.h) > u64::from(MAX_SHEET_CELLS) {
            return Err(format!(
                "Too many pixels for one sheet at {}×{} — remove a frame or use a smaller size",
                self.w, self.h
            ));
        }
        let slots = spec_slots(&self.spec, defs);
        if let Some(slot) = slots.iter().find(|s| s.name == name) {
            if slot.count >= MAX_TRACK_FRAMES as usize {
                return Ok(false);
            }
            self.insert_frame_at(slot.start + slot.count);
            if let Some(t) = self.spec.tracks.iter_mut().find(|t| t.name == name) {
                t.frames += 1;
            }
            self.frame = slot.start + slot.count;
        } else {
            let Some(def) = defs.iter().find(|d| d.name == name) else {
                return Ok(false);
            };
            self.insert_frame_at(self.work.down.len());
            self.spec.tracks.push(Track {
                name: name.to_owned(),
                frames: 1,
                play: def.play,
            });
            self.frame = self.work.down.len() - 1;
        }
        self.dirty = true;
        Ok(true)
    }

    /// `removeTrackFrame`: removes the LAST frame of the track; false when refused.
    pub fn remove_track_frame(&mut self, name: &str) -> bool {
        let defs = self.defs();
        let def = defs.iter().find(|d| d.name == name);
        let slot = spec_slots(&self.spec, defs)
            .into_iter()
            .find(|s| s.name == name);
        let (Some(def), Some(slot)) = (def, slot) else {
            return false;
        };
        if slot.count <= def.min as usize {
            return false;
        }
        self.remove_frame_at(slot.start + slot.count - 1);
        if let Some(t) = self.spec.tracks.iter_mut().find(|t| t.name == name) {
            t.frames -= 1;
        }
        self.spec.tracks.retain(|t| t.frames != 0);
        self.frame = self.frame.min(self.work.down.len().saturating_sub(1));
        self.dirty = true;
        if self.preview_pose == name && !self.spec.tracks.iter().any(|t| t.name == name) {
            self.set_preview_pose("walk");
        }
        true
    }

    /// `toggleTrackPlay`.
    pub fn toggle_track_play(&mut self, name: &str) {
        let Some(t) = self.spec.tracks.iter_mut().find(|t| t.name == name) else {
            return;
        };
        t.play = if t.play == Play::PingPong {
            Play::Loop
        } else {
            Play::PingPong
        };
        self.dirty = true;
        if self.preview_pose == name {
            self.restart_preview();
        }
    }

    /// `setPreviewPose`: choose a pose and restart.
    pub fn set_preview_pose(&mut self, pose: &str) {
        self.preview_pose = pose.to_owned();
        self.restart_preview();
    }

    /// `startPreview`: the index goes back to 0 (the view resets its timer on this counter).
    pub fn restart_preview(&mut self) {
        self.preview_restarts += 1;
    }

    /// `renderPoseOptions`: the poses present in the spec in preset order, `idle` appended if the
    /// spec has none, and the current pose repaired if it vanished. Returns `(name, label)`.
    pub fn pose_options(&mut self) -> Vec<(String, String)> {
        let defs = self.defs();
        let present: Vec<&str> = self.spec.tracks.iter().map(|t| t.name.as_str()).collect();
        let mut names: Vec<String> = defs
            .iter()
            .filter(|d| present.contains(&d.name))
            .map(|d| d.name.to_owned())
            .collect();
        if !names.iter().any(|n| n == "idle") {
            names.push("idle".into());
        }
        if !names.contains(&self.preview_pose) {
            self.preview_pose = if names.iter().any(|n| n == "walk") {
                "walk".into()
            } else {
                names[0].clone()
            };
            self.restart_preview();
        }
        names
            .into_iter()
            .map(|n| {
                let label = defs.iter().find(|d| d.name == n).map_or_else(
                    || {
                        let mut c = n.chars();
                        c.next()
                            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                            .unwrap_or_default()
                    },
                    |d| d.label.to_owned(),
                );
                (n, label)
            })
            .collect()
    }

    /// `poseFrames`: the frame indices the preview cycles for a pose.
    pub fn pose_frames(&self, pose: &str) -> Vec<usize> {
        let slots = spec_slots(&self.spec, self.defs());
        let walk = slots.iter().find(|s| s.name == "walk");
        let stand = walk.map_or(0, |w| w.start + 1.min(w.count.saturating_sub(1)));
        let Some(slot) = slots.iter().find(|s| s.name == pose) else {
            return vec![stand];
        };
        let mut seq: Vec<usize> = (0..slot.count).map(|i| slot.start + i).collect();
        if slot.play == Play::PingPong && seq.len() > 2 {
            for i in (1..=slot.count - 2).rev() {
                seq.push(slot.start + i);
            }
        }
        seq
    }

    /// `previewFrameMs(pose, kind)`.
    pub fn preview_frame_ms(&self, pose: &str) -> u32 {
        use pa_shared::cadence::{PawnKind, preview_frame_ms_str};
        preview_frame_ms_str(
            pose,
            if self.cfg().spawn_config {
                PawnKind::Pet
            } else {
                PawnKind::Character
            },
        )
    }

    fn dir_len(&self, d: Dir) -> usize {
        match d {
            Dir::Left => self
                .work
                .left
                .as_ref()
                .map_or(self.work.right.len(), Vec::len),
            _ => self.work.stored(d).map_or(0, Vec::len),
        }
    }

    /// `dirFrames(d).length`.
    pub fn frames_in(&self, d: Dir) -> usize {
        self.dir_len(d)
    }

    /// One frame of a direction; `left` mirrors `right` until it is materialised.
    pub fn dir_frame(&self, d: Dir, i: usize) -> Option<Frame> {
        match d {
            Dir::Left => match &self.work.left {
                Some(l) => l.get(i).cloned(),
                None => self.work.right.get(i).map(Frame::mirrored),
            },
            _ => self.work.stored(d).and_then(|v| v.get(i).cloned()),
        }
    }

    /// `ensureLeft`: seeds `left` from a mirrored right. Does not touch `dirty`.
    pub fn ensure_left(&mut self) {
        if self.work.left.is_none() {
            self.work.left = Some(self.work.right.iter().map(Frame::mirrored).collect());
        }
    }

    fn frames_mut(&mut self, d: Dir) -> &mut Vec<Frame> {
        if d == Dir::Left {
            self.ensure_left();
        }
        match d {
            Dir::Down => &mut self.work.down,
            Dir::Up => &mut self.work.up,
            Dir::Right => &mut self.work.right,
            Dir::Left => self.work.left.get_or_insert_with(Vec::new),
        }
    }

    /// The editable frame (materialising `left`), or `None` when the index is out of range.
    pub fn current_frame_mut(&mut self) -> Option<&mut Frame> {
        let (d, i) = (self.dir, self.frame);
        self.frames_mut(d).get_mut(i)
    }

    /// `isDefaultLayout`: 16x32 with exactly walk 3 pingpong, typing 2 loop, reading 2 loop.
    pub fn is_default_layout(&self) -> bool {
        if self.w != 16 || self.h != 32 {
            return false;
        }
        let t = &self.spec.tracks;
        t.len() == 3
            && t[0].name == "walk"
            && t[0].frames == 3
            && t[0].play == Play::PingPong
            && t[1].name == "typing"
            && t[1].frames == 2
            && t[1].play == Play::Loop
            && t[2].name == "reading"
            && t[2].frames == 2
            && t[2].play == Play::Loop
    }

    /// The name shown and saved: `work.name || charName()`.
    pub fn display_name(&self) -> String {
        match &self.name {
            Some(n) if !n.is_empty() => n.clone(),
            _ => self.id.clone(),
        }
    }

    /// The name field's `oninput`: sanitise, store `clean || undefined`, dirty. Returns the text
    /// the field must now show.
    pub fn set_name(&mut self, raw: &str) -> String {
        let clean = sanitize_name(raw);
        self.name = if clean.is_empty() {
            None
        } else {
            Some(clean.clone())
        };
        self.dirty = true;
        clean
    }

    /// The pet kind parsed from the slot id (`dog_0` -> dog).
    pub fn pet_kind(&self) -> Option<PetKind> {
        if !self.cfg().spawn_config {
            return None;
        }
        let k = self.id.split('_').next().unwrap_or("");
        PetKind::ALL.iter().copied().find(|p| p.as_str() == k)
    }

    /// The pet config row's `onConfig`: every number is `round(Number(text))` clamped, a
    /// non-finite one keeps the previous value, a reversed pair is swapped, the whole config is
    /// replaced and dirty is set.
    pub fn apply_pet_config(
        &mut self,
        active: bool,
        min_text: &str,
        max_text: &str,
        conc_text: &str,
        behaviors: pa_shared::spec::PetBehaviors,
    ) {
        let Some(cur) = self.pet_config else { return };
        let clamp = |v: &str, lo: f64, hi: f64, d: u32| -> u32 {
            let n = pa_shared::js::math_round(pa_shared::js::string_to_number(v));
            if n.is_finite() {
                n.clamp(lo, hi) as u32
            } else {
                d
            }
        };
        let mut min = clamp(min_text, 5.0, 3600.0, cur.min_sec);
        let mut max = clamp(max_text, 5.0, 3600.0, cur.max_sec);
        if min > max {
            std::mem::swap(&mut min, &mut max);
        }
        self.pet_config = Some(PetConfig {
            active,
            min_sec: min,
            max_sec: max,
            max_concurrent: clamp(conc_text, 1.0, 8.0, cur.max_concurrent),
            behaviors,
        });
        self.dirty = true;
    }

    // ---- painting (3.7.5) -------------------------------------------------------------------

    /// Applies the paint, erase or pick tool at a cell. Pick returns the picked colour (dropping
    /// alpha) and switches to paint; a transparent cell does nothing. Returns whether anything
    /// changed.
    pub fn apply_tool(&mut self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return false;
        }
        let (xu, yu) = (x as usize, y as usize);
        match self.tool {
            Tool::Pick => {
                let (d, i) = (self.dir, self.frame);
                let at = self.dir_frame(d, i).and_then(|f| f.get(xu, yu));
                if let Some(p) = at
                    && p[3] != 0
                {
                    self.color = [p[0], p[1], p[2], 255];
                    self.tool = Tool::Paint;
                }
                false
            }
            Tool::Paint | Tool::Erase => {
                let value = if self.tool == Tool::Paint {
                    self.color
                } else {
                    crate::sprite::EMPTY
                };
                let (w, h) = (self.w as usize, self.h as usize);
                let Some(f) = self.current_frame_mut() else {
                    return false;
                };
                // The TS writes into whatever row array is there; a cell outside it is ignored.
                if xu >= f.w || yu >= f.h || w == 0 || h == 0 {
                    return false;
                }
                f.set(xu, yu, value);
                self.dirty = true;
                true
            }
            Tool::Select => false,
        }
    }

    /// The marquee: pointer-down records a cell clamped into the frame; a drag extends it.
    pub fn select_between(&mut self, start: (i32, i32), cur: (i32, i32)) {
        let cl = |v: i32, hi: u32| v.clamp(0, hi as i32 - 1);
        let (sx, sy) = (cl(start.0, self.w), cl(start.1, self.h));
        let (cx, cy) = (cl(cur.0, self.w), cl(cur.1, self.h));
        self.selection = Some(rect_from_corners(sx, sy, cx, cy));
    }

    /// Pointer-up of a select drag: copies the region into the clipboard. Returns the status.
    pub fn copy_selection(&mut self) -> Option<String> {
        let sel = self.selection?;
        let f = self.dir_frame(self.dir, self.frame)?;
        clipboard::set(copy_region(&f, sel));
        Some(format!("Copied {}×{}", sel.w, sel.h))
    }

    /// The Paste button (`doPaste`). Returns the status.
    pub fn paste(&mut self) -> String {
        let Some(clip) = clipboard::get() else {
            return "Nothing copied yet".to_owned();
        };
        let (ox, oy) = self.selection.map_or((0, 0), |s| (s.x, s.y));
        if let Some(f) = self.current_frame_mut() {
            paste_region(f, &clip, ox, oy);
        }
        self.dirty = true;
        "Pasted ✓".to_owned()
    }

    /// `Clear current frame`.
    pub fn clear_current_frame(&mut self) {
        let (w, h) = (self.w as usize, self.h as usize);
        let i = self.frame;
        let d = self.dir;
        let v = self.frames_mut(d);
        if i < v.len() {
            v[i] = Frame::empty(w, h);
        }
        self.dirty = true;
    }

    /// Picks a direction (`b.onclick`): the frame is clamped to the new row.
    pub fn set_dir(&mut self, d: Dir) {
        self.dir = d;
        self.frame = self.frame.min(self.dir_len(d).saturating_sub(1));
    }

    // ---- save and export (3.7.8, 3.7.9) -----------------------------------------------------

    /// `doSave`'s checks, before anything is encoded: a name, then the pixel budget. On success
    /// the spec frame is set, `left` is materialised and the session is ready to encode.
    pub fn prepare_save(&mut self) -> Result<(), String> {
        if self
            .name
            .as_deref()
            .is_none_or(|n| pa_shared::js::trim(n).is_empty())
        {
            return Err("Name required before saving".to_owned());
        }
        if self.sheet_cells() > u64::from(MAX_SHEET_CELLS) {
            return Err(
                "Sheet too large to save — fewer frames or a smaller frame size".to_owned(),
            );
        }
        self.spec.frame_w = self.w;
        self.spec.frame_h = self.h;
        self.ensure_left();
        Ok(())
    }

    /// `encodeSheetPng`'s geometry: `frames x 4` cells, rows down, up, right, left.
    pub fn sheet_image(&self) -> RgbaImage {
        encode_sheet(&self.work, self.w as usize, self.h as usize)
    }

    /// The sheet as PNG bytes (the one encoder of save and export).
    pub fn sheet_png(&self) -> Result<Vec<u8>, String> {
        pa_media::encode_png(&self.sheet_image())
            .map_err(|e| format!("Could not encode the sheet: {}", encode_message(&e)))
    }

    /// The `X-Pixel-Sheet` value: `JSON.stringify({name, spec?, petConfig?})` in that key order.
    pub fn sheet_header(&self) -> String {
        let spec = spec_json(&self.spec);
        let pet = self.pet_config.map(|p| pet_config_json(&p));
        pa_net::routes::art::sheet_header(
            &self.display_name_for_header(),
            Some(&spec),
            pet.as_deref(),
        )
    }

    fn display_name_for_header(&self) -> String {
        self.name.clone().unwrap_or_default()
    }

    /// The export manifest: `JSON.stringify({frame:{w,h}, tracks}, null, 2)`.
    pub fn export_manifest(&self) -> String {
        manifest_json(&self.spec)
    }

    /// `<name or id>`: the export file stem.
    pub fn export_stem(&self) -> String {
        self.display_name()
    }

    /// The status text of `doExport`.
    pub fn export_status(&self) -> &'static str {
        if self.is_default_layout() {
            "Exported PNG (4 rows: front, back, right, left)"
        } else {
            "Exported PNG + manifest (rename both to char_N.*)"
        }
    }

    /// The Save button is enabled iff the name is non-empty after trim.
    pub fn can_save(&self) -> bool {
        self.name
            .as_deref()
            .is_some_and(|n| !pa_shared::js::trim(n).is_empty())
    }

    /// The tooltip while Save is disabled.
    pub const SAVE_DISABLED_TIP: &'static str = "Enter a name first";

    /// After a successful save: dirty clears and the status names the entry.
    pub fn saved_ok(&mut self) -> String {
        self.dirty = false;
        format!("Saved {} ✓", self.display_name())
    }

    /// Reloads from the (re-broadcast) template, as the 250 ms timer does: replaces the work
    /// copy, clears dirty and the selection.
    pub fn reload_from(&mut self, tpl: &Template) {
        let carry = self.carry();
        let cat = self.category;
        let restarts = self.preview_restarts;
        *self = EditSession::from_template(cat, tpl, &carry);
        self.preview_restarts = restarts;
    }
}

fn encode_message(e: &pa_media::MediaError) -> String {
    match e {
        pa_media::MediaError::Encode(m) => m.clone(),
        other => other.to_string(),
    }
}

/// `encodeSheetPng`: draws the rows into one `frames x 4` sheet of `w x h` cells. `left` is a
/// mirrored right when absent or empty. Empty cells stay transparent.
pub fn encode_sheet(rows: &Work, w: usize, h: usize) -> RgbaImage {
    let left: Vec<Frame> = match &rows.left {
        Some(l) if !l.is_empty() => l.clone(),
        _ => rows.right.iter().map(Frame::mirrored).collect(),
    };
    let order: [&[Frame]; 4] = [&rows.down, &rows.up, &rows.right, &left];
    let frames = order.iter().map(|r| r.len()).max().unwrap_or(0).max(1);
    let mut img = RgbaImage::new((frames * w) as u32, (4 * h) as u32);
    let stride = frames * w;
    for (row, arr) in order.iter().enumerate() {
        for (f, sprite) in arr.iter().enumerate().take(frames) {
            for y in 0..h {
                for x in 0..w {
                    let Some(p) = sprite.get(x, y) else { continue };
                    if p[3] == 0 {
                        continue;
                    }
                    let i = ((row * h + y) * stride + f * w + x) * 4;
                    img.pixels[i..i + 4].copy_from_slice(&p);
                }
            }
        }
    }
    img
}

/// `sheetTemplate`: all four rows of a sheet as frames, `left` mirrored from `right` when the
/// file has fewer than four rows (`sheetCellPixels`'s rule). Pixels are read exactly (DEV-ED-1:
/// the browser reads them through a premultiplied canvas, which loses colour at low alpha).
pub fn sheet_template(img: &RgbaImage, frame_w: u32, frame_h: u32) -> Work {
    let (fw, fh) = (frame_w.max(1) as usize, frame_h.max(1) as usize);
    let cols = (img.width as usize / fw).max(1);
    let rows = (img.height as usize / fh).max(1);
    let q = img;
    let row_frames = |dir: usize| -> Vec<Frame> {
        let mirror = dir == 3 && rows < 4;
        let src = if mirror { 2 } else { dir.min(rows - 1) };
        (0..cols)
            .map(|c| {
                let f = Frame::from_image(q, c * fw, src * fh, fw, fh);
                if mirror { f.mirrored() } else { f }
            })
            .collect()
    };
    Work {
        down: row_frames(0),
        up: row_frames(1),
        right: row_frames(2),
        left: Some(row_frames(3)),
    }
}

// ---- JSON in the order JSON.stringify writes it ------------------------------------------------

#[derive(Serialize)]
struct FrameJson {
    w: u32,
    h: u32,
}

#[derive(Serialize)]
struct TrackJson<'a> {
    name: &'a str,
    frames: u32,
    play: &'a str,
}

#[derive(Serialize)]
struct SpecJson<'a> {
    frame: FrameJson,
    tracks: Vec<TrackJson<'a>>,
}

fn spec_struct(spec: &CharacterSpec) -> SpecJson<'_> {
    SpecJson {
        frame: FrameJson {
            w: spec.frame_w,
            h: spec.frame_h,
        },
        tracks: spec
            .tracks
            .iter()
            .map(|t| TrackJson {
                name: &t.name,
                frames: t.frames,
                play: t.play.as_str(),
            })
            .collect(),
    }
}

/// `JSON.stringify(spec)`.
pub fn spec_json(spec: &CharacterSpec) -> String {
    serde_json::to_string(&spec_struct(spec)).unwrap_or_default()
}

/// `JSON.stringify(spec, null, 2)`.
pub fn manifest_json(spec: &CharacterSpec) -> String {
    serde_json::to_string_pretty(&spec_struct(spec)).unwrap_or_default()
}

/// `JSON.stringify(petConfig)`: `active, minSec, maxSec, maxConcurrent, behaviors{rest, chase,
/// flee, feedDrink, talk}`.
pub fn pet_config_json(p: &PetConfig) -> String {
    format!(
        "{{\"active\":{},\"minSec\":{},\"maxSec\":{},\"maxConcurrent\":{},\"behaviors\":{{\"rest\":{},\"chase\":{},\"flee\":{},\"feedDrink\":{},\"talk\":{}}}}}",
        p.active,
        p.min_sec,
        p.max_sec,
        p.max_concurrent,
        p.behaviors.rest,
        p.behaviors.chase,
        p.behaviors.flee,
        p.behaviors.feed_drink,
        p.behaviors.talk
    )
}

/// `newId` of the `agent` category: `char_<n>` for the smallest `n >= 0` that is unused.
pub fn new_char_id(existing: &[String]) -> String {
    (0..)
        .map(|n| format!("char_{n}"))
        .find(|id| !existing.iter().any(|e| e == id))
        .unwrap_or_else(|| "char_0".to_owned())
}

/// `skinLabel`: the name, or the id when unnamed; the id is appended in parentheses only when
/// another skin shares the name.
pub fn skin_label(id: &str, name: Option<&str>, others: &[(String, Option<String>)]) -> String {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return id.to_owned();
    };
    let dup = others
        .iter()
        .any(|(oid, on)| oid != id && on.as_deref() == Some(name));
    if dup {
        format!("{name} ({id})")
    } else {
        name.to_owned()
    }
}

/// The labels of the pet relation rows (`renderConfigRow`): `(chase label, flee label)` with
/// `None` where the list is empty and the switch is hidden.
pub fn pet_relation_labels(kind: Option<PetKind>) -> (Option<String>, Option<String>) {
    let say = |ks: &[PetKind]| {
        ks.iter()
            .map(|k| format!("{}s", k.as_str()))
            .collect::<Vec<_>>()
            .join(" / ")
    };
    let (hunts, hunted_by) = match kind {
        Some(k) => (k.hunts().to_vec(), k.flees_from()),
        None => (Vec::new(), Vec::new()),
    };
    (
        (!hunts.is_empty()).then(|| format!("Chase {}", say(&hunts))),
        (!hunted_by.is_empty()).then(|| format!("Flee {}", say(&hunted_by))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize() {
        assert_eq!(sanitize_name("  a\tb   c  "), "ab c");
        assert_eq!(sanitize_name("héllo"), "hllo");
        assert_eq!(sanitize_name(&"x".repeat(40)).len(), 32);
        assert_eq!(sanitize_name(" "), "");
    }

    #[test]
    fn derive() {
        let t = derive_spec_tracks(9, AGENT_TRACKS);
        assert_eq!(
            t.iter().map(|t| t.frames).collect::<Vec<_>>(),
            vec![3, 2, 2, 2]
        );
        let t = derive_spec_tracks(0, PET_TRACKS);
        assert_eq!((t[0].name.as_str(), t[0].frames), ("walk", 1));
    }
}
