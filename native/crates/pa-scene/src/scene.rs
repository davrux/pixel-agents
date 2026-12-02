//! The scene: state, construction, and the mirrors of the synced collections (SCENE-10..15).
//!
//! Behaviour is split across the modules of this crate as further `impl Scene` blocks:
//! `dispatch` (room messages), `input` (pointer and keys), `frame` (the per-frame update order),
//! `furniture` (rebuild, click queries, televisions), `overlay` (tooltip, labels, bubbles, kart
//! prompt), `race` (model, sound edges, HUD actions), `calls` (conference and meeting areas),
//! `zone` (zone choice, travel, join failure and leave).

use crate::calls::CallState;
use crate::input::InputState;
use crate::intent::{FocusState, SceneIntent, SoundCue};
use crate::ordered::Ordered;
use crate::race::RaceSoundState;
use crate::view::{
    CharacterView, KartView, LoadFlags, Overlays, PetView, SceneView, Tooltip, TvView,
};
use pa_motion::anim::{CharClock, WarpClock, WarpPhase};
use pa_motion::idle::BusyInputs;
use pa_motion::interp::{Kart, KartSnap, Pawn};
use pa_motion::{Camera, camera::DEFAULT_ZOOM};
use pa_shared::enums::{
    CharacterPose, CharacterState, ControllerKind, Direction, PetKind, PetState,
};
use pa_shared::layout::default_layout;
use pa_shared::templates::TemplateStore;
use pa_wire::{
    CharacterSync, Collection, KartSync, PetSync, RoomState, StateEvent, TvScreenSync,
    ViewerSettings,
};
use std::collections::{HashMap, HashSet};

/// What a restart carries over from the previous page lifetime (scene.md section 5: values the
/// TypeScript keeps in `localStorage`; everything else starts empty, RENDER-52).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SceneConfig {
    /// `pa-viewer-char`: the skin this viewer pinned locally (adopted before `viewerIdentity`).
    pub pinned_skin: Option<String>,
    /// `pa-viewer-name`: a locally chosen display name (anonymous dev mode only).
    pub name_override: Option<String>,
    /// Initial window size in CSS px.
    pub view_size: Option<(f64, f64)>,
}

/// The scene.
pub struct Scene {
    pub(crate) view: SceneView,
    /// The monotonic wall clock in ms, as the host last set it: bubble expiry, kart snapshot
    /// age and the double-click window all read it (one clock, scene.md 7).
    pub(crate) now_ms: f64,
    pub(crate) my_user_id: String,
    pub(crate) identity_resolved: bool,
    pub(crate) viewer_username: String,
    pub(crate) name_override: Option<String>,
    pub(crate) is_admin: bool,
    pub(crate) zone_admin: bool,
    /// The previous bubble of each character, for the chime edge (SCENE-37).
    pub(crate) prev_bubble: HashMap<i32, String>,
    pub(crate) furniture_on: HashSet<String>,
    pub(crate) furniture_dirty: bool,
    pub(crate) tv_dirty: bool,
    /// `loading !== null`: `update()` returns at once, nothing is drawn.
    pub(crate) loading: bool,
    pub(crate) focus: FocusState,
    pub(crate) input: InputState,
    pub(crate) race_sound: RaceSoundState,
    pub(crate) calls: CallState,
    pub(crate) pending_records: Option<serde_json::Value>,
    pub(crate) pending_meeting_kiosk: Option<(i32, i32)>,
    pub(crate) work_status: String,
    pub(crate) voice_channel: String,
    pub(crate) busy_inputs: BusyInputs,
    /// What the last overlay pass drew for the tooltip; a differing tooltip keeps the scene busy.
    pub(crate) tip_drawn: Option<Tooltip>,
    pub(crate) leaving_intentionally: bool,
    pub(crate) reconnecting: bool,
    /// Owned avatars (`pa:<user>`) kept so they can be re-applied after a gallery reload.
    pub(crate) avatars: Vec<(String, pa_shared::templates::TemplateData)>,
    /// Sheet columns the asset layer registered per skin (`sheetColumns`); the spec's frame count
    /// stands in until it does.
    pub(crate) sheet_columns: HashMap<String, u32>,
    pub(crate) was_driving: bool,
    /// Intents raised inside a frame, drained by [`Scene::take_intents`].
    pub(crate) deferred: Vec<SceneIntent>,
}

pub(crate) fn mk_view(zone: &str, cfg: &SceneConfig) -> SceneView {
    let (w, h) = cfg.view_size.unwrap_or((1400.0, 813.0));
    SceneView {
        identity: None,
        settings: ViewerSettings::default(),
        zone: zone.to_owned(),
        zones: Vec::new(),
        layout: Some(default_layout()),
        layout_generation: 0,
        catalog: None,
        placements: Vec::new(),
        furniture: Vec::new(),
        characters: Ordered::new(),
        pets: Ordered::new(),
        karts: Ordered::new(),
        race: Default::default(),
        race_model: None,
        slicks: Vec::new(),
        tvs: Vec::new(),
        tv_targets: Vec::new(),
        bubbles: Vec::new(),
        overlays: Overlays::default(),
        camera: Camera::new(w, h),
        hover: None,
        selection: None,
        cursor_pointer: false,
        my_player_id: None,
        portal_picker: None,
        mismatch_flag: false,
        status: String::new(),
        arrive_pick_active: false,
        loaded: LoadFlags::default(),
        bundled_skin_ids: Vec::new(),
        templates: TemplateStore::new(),
        agent_token: String::new(),
        my_skin: cfg.pinned_skin.clone(),
        my_avatar_id: None,
        my_kart_spec: ViewerSettings::default().kart_spec,
        sound_on: true,
        busy_reason: None,
    }
}

impl Scene {
    /// A fresh scene for one zone visit: every per-zone cache starts empty, the camera starts at
    /// zoom 1.5 on the first layout (RENDER-52).
    pub fn new(zone: &str) -> Scene {
        Scene::with_config(zone, SceneConfig::default())
    }

    /// [`Scene::new`] with the values that outlive a page lifetime.
    pub fn with_config(zone: &str, cfg: SceneConfig) -> Scene {
        Scene {
            view: mk_view(zone, &cfg),
            now_ms: 0.0,
            my_user_id: String::new(),
            identity_resolved: false,
            viewer_username: cfg.name_override.clone().unwrap_or_default(),
            name_override: cfg.name_override,
            is_admin: false,
            zone_admin: false,
            prev_bubble: HashMap::new(),
            furniture_on: HashSet::new(),
            furniture_dirty: false,
            tv_dirty: false,
            loading: false,
            focus: FocusState::default(),
            input: InputState::default(),
            race_sound: RaceSoundState::default(),
            calls: CallState::default(),
            pending_records: None,
            pending_meeting_kiosk: None,
            work_status: String::new(),
            voice_channel: String::new(),
            busy_inputs: BusyInputs::default(),
            tip_drawn: None,
            leaving_intentionally: false,
            reconnecting: false,
            avatars: Vec::new(),
            sheet_columns: HashMap::new(),
            was_driving: false,
            deferred: Vec::new(),
        }
    }

    /// Starts over for a new zone visit (zone travel and reconnect reload the whole client in the
    /// TypeScript, RENDER-52): every per-zone cache is dropped, the camera forgets its zoom, the
    /// race engine is silenced. Returns the intents that silencing needs.
    pub fn restart(&mut self, zone: &str) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        if self.race_sound.engine_running {
            out.push(SceneIntent::Cue(SoundCue::EngineStop));
        }
        let cfg = SceneConfig {
            pinned_skin: self.view.my_skin.clone(),
            name_override: self.name_override.clone(),
            view_size: Some((self.view.camera.width, self.view.camera.height)),
        };
        *self = Scene::with_config(zone, cfg);
        out
    }

    /// The read-only view.
    pub fn view(&self) -> &SceneView {
        &self.view
    }

    /// Sets the monotonic wall clock (ms). Call it before delivering state, messages or input:
    /// bubbles expire, karts age and clicks pair up by it. [`pa_motion::clock::VirtualStep::wall_ms`]
    /// is on the same clock.
    pub fn set_now_ms(&mut self, now_ms: f64) {
        self.now_ms = now_ms;
    }

    /// The loading phase is running (`loading !== null`): the frame update does nothing.
    pub fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
    }

    /// Who owns the keyboard outside the scene (chrome text fields, the arcade, Matrix).
    pub fn set_focus(&mut self, focus: FocusState) {
        self.focus = focus;
    }

    /// The window size changed (CSS px): bounds are recomputed, zoom and centre are left alone.
    pub fn resize(&mut self, width: f64, height: f64) {
        let driving = self.my_kart_index().is_some();
        self.view.camera.resize(width, height, driving);
        self.view.camera.pre_render();
    }

    /// The asset layer registered a sheet: `posePlaybackLength` then reads its real column count
    /// instead of the spec's frame count (`sheetColumns(skin)`).
    pub fn set_sheet_columns(&mut self, skin: &str, columns: u32) {
        self.sheet_columns.insert(skin.to_owned(), columns);
    }

    /// The viewer's own kart (`myKart()`): the one whose driver is this viewer, read from live
    /// state every call.
    pub(crate) fn my_kart_index(&self) -> Option<i32> {
        let me = self.view.my_player_id?;
        self.view
            .karts
            .iter()
            .find(|(_, k)| k.driver_id == me)
            .map(|(id, _)| id)
    }

    /// `characterLabel(ch)`.
    pub(crate) fn character_label(ch: &CharacterView) -> String {
        match ch.controller {
            ControllerKind::Human => {
                if !ch.folder_name.is_empty() {
                    ch.folder_name.clone()
                } else {
                    ch.agent_name.clone()
                }
            }
            // A computer driver has a name of its own rather than an owner's.
            ControllerKind::Racer => ch.folder_name.clone(),
            _ => {
                let owner = if !ch.folder_name.is_empty() {
                    &ch.folder_name
                } else {
                    &ch.agent_name
                };
                if owner.is_empty() {
                    String::new()
                } else {
                    format!("{owner}-Agent")
                }
            }
        }
    }

    // ----------------------------------------------------------------------------- state mirrors

    /// Applies decoded state events to the mirrors (`bindState`, SCENE-10..15). `state` is the
    /// decoder's mirror AFTER the events; the scene reads the entries the events name.
    /// Returns the chimes a character change raised.
    pub fn on_state(&mut self, state: &RoomState, events: &[StateEvent]) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        for ev in events {
            match ev {
                StateEvent::Added(c, key) => self.entry_added(state, *c, key, &mut out),
                StateEvent::Changed(c, key, _) => self.entry_changed(state, *c, key, &mut out),
                StateEvent::Removed(c, key) => self.entry_removed(*c, key),
                StateEvent::RaceChanged => self.view.race = state.race.clone(),
                StateEvent::FurnitureOnChanged => {
                    self.furniture_on = state.furniture_on.iter().cloned().collect();
                    self.furniture_dirty = true;
                }
                StateEvent::SlicksChanged => {
                    // The whole list is re-copied on every add, change and remove.
                    self.view.slicks = state.slicks.clone();
                }
            }
        }
        out
    }

    fn entry_added(
        &mut self,
        state: &RoomState,
        c: Collection,
        key: &str,
        out: &mut Vec<SceneIntent>,
    ) {
        match c {
            Collection::Characters => {
                let (Some(id), Some(cs)) = (parse_key(key), state.characters.get(key)) else {
                    return;
                };
                let mut rc = blank_char(id, cs);
                let bad = apply_char(&mut rc, cs, self.view.my_player_id);
                self.dir_check(bad, cs.dir, "character", out);
                // No slide-in: drawn where it is stated. Marked placed at once, because the
                // TypeScript sets `x = tx` at add and a patch before the first synced frame must
                // not drag the drawn position with it.
                rc.pawn = placed(cs.x, cs.y);
                // The chime baseline: joining a zone never chimes for bubbles already showing.
                self.prev_bubble.insert(id, cs.bubble.clone());
                self.view.characters.insert(id, rc);
            }
            Collection::Pets => {
                let (Some(id), Some(ps)) = (parse_key(key), state.pets.get(key)) else {
                    return;
                };
                let mut rp = PetView {
                    id,
                    pawn: placed(ps.x, ps.y),
                    dir: Direction::Down,
                    kind: PetKind::Dog,
                    variant: 0,
                    state: PetState::Idle,
                    frame: 0,
                    effect: None,
                    effect_timer: 0.0,
                    rest_lift: 0,
                    scuffle_partner: None,
                };
                let bad = apply_pet(&mut rp, ps);
                self.dir_check(bad, ps.dir, "pet", out);
                rp.pawn = placed(ps.x, ps.y);
                self.view.pets.insert(id, rp);
            }
            Collection::Karts => {
                let (Some(id), Some(ks)) = (parse_key(key), state.karts.get(key)) else {
                    return;
                };
                let snap = KartSnap {
                    tx: ks.x,
                    ty: ks.y,
                    vx: f64::from(ks.vx),
                    vy: f64::from(ks.vy),
                    heading: f64::from(ks.heading) / 100.0,
                    snap_at_ms: self.now_ms,
                };
                let mut rk = KartView {
                    id,
                    snap,
                    drawn: Kart::at(&snap),
                    driver_id: 0,
                    owner_id: 0,
                    lap: 0,
                    gate: 0,
                    finished: false,
                    sliding: false,
                    place: 0,
                    last_lap_ms: 0,
                    best_lap_ms: 0,
                    total_ms: 0,
                    art: 0,
                    wrong_way: false,
                    progress: 0.0,
                    item: 0,
                    shield_tenths: 0,
                    rescued: false,
                };
                apply_kart(&mut rk, ks, self.now_ms);
                // x, y = tx, ty and drawHeading = heading at add.
                rk.drawn = Kart::at(&rk.snap);
                self.view.karts.insert(id, rk);
            }
            Collection::TvScreens => {
                if let Some(tv) = state.tv_screens.get(key) {
                    self.read_tv(key, tv);
                }
            }
        }
    }

    fn entry_changed(
        &mut self,
        state: &RoomState,
        c: Collection,
        key: &str,
        out: &mut Vec<SceneIntent>,
    ) {
        match c {
            Collection::Characters => {
                let (Some(id), Some(cs)) = (parse_key(key), state.characters.get(key)) else {
                    return;
                };
                let me = self.view.my_player_id;
                let Some(rc) = self.view.characters.get_mut(id) else {
                    return;
                };
                let bad = apply_char(rc, cs, me);
                self.dir_check(bad, cs.dir, "character", out);
                self.check_sounds(id, cs, out);
            }
            Collection::Pets => {
                let (Some(id), Some(ps)) = (parse_key(key), state.pets.get(key)) else {
                    return;
                };
                let Some(rp) = self.view.pets.get_mut(id) else {
                    return;
                };
                let bad = apply_pet(rp, ps);
                self.dir_check(bad, ps.dir, "pet", out);
            }
            Collection::Karts => {
                let (Some(id), Some(ks)) = (parse_key(key), state.karts.get(key)) else {
                    return;
                };
                let now = self.now_ms;
                if let Some(rk) = self.view.karts.get_mut(id) {
                    apply_kart(rk, ks, now);
                }
            }
            Collection::TvScreens => {
                if let Some(tv) = state.tv_screens.get(key) {
                    self.read_tv(key, tv);
                }
            }
        }
    }

    fn entry_removed(&mut self, c: Collection, key: &str) {
        match c {
            Collection::Characters => {
                if let Some(id) = parse_key(key) {
                    self.view.characters.remove(id);
                    self.prev_bubble.remove(&id);
                    // The name label is rebuilt from the characters on the next overlay pass.
                    self.view.overlays.name_labels.retain(|l| l.id != id);
                }
            }
            Collection::Pets => {
                if let Some(id) = parse_key(key) {
                    self.view.pets.remove(id);
                }
            }
            Collection::Karts => {
                if let Some(id) = parse_key(key) {
                    self.view.karts.remove(id);
                }
            }
            Collection::TvScreens => {
                self.view.tvs.retain(|t| t.key != key);
                self.tv_dirty = true;
            }
        }
    }

    /// A synced `dir` outside 0..=3 means the decoder read the wrong schema: report once.
    fn dir_check(&mut self, bad: bool, raw: u8, place: &str, out: &mut Vec<SceneIntent>) {
        if bad {
            self.report_state_mismatch(&Direction::mismatch_text(place, raw), out);
        }
    }

    /// The decoder (or the scene itself) found a synced value out of range: raise the flag and
    /// the update chip, once for the life of the scene.
    pub fn report_state_mismatch(&mut self, detail: &str, out: &mut Vec<SceneIntent>) {
        if !self.view.mismatch_flag {
            self.view.mismatch_flag = true;
            out.push(SceneIntent::StateMismatch(detail.to_owned()));
        }
    }

    /// The decoder's own `state_mismatch()` (WIRE-12) as an intent, once. Call it after every
    /// batch of decoded events; later calls return nothing.
    pub fn on_decoder_mismatch(&mut self, detail: Option<&str>) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        if let Some(d) = detail {
            self.report_state_mismatch(d, &mut out);
        }
        out
    }

    /// `readTv`: a picture is four fields; any add, change or remove marks the televisions dirty.
    fn read_tv(&mut self, key: &str, tv: &TvScreenSync) {
        let v = TvView {
            key: key.to_owned(),
            src: tv.src.clone(),
            // `Number(x) || 1`
            frame_w: if tv.frame_w == 0 {
                1
            } else {
                u32::from(tv.frame_w)
            },
            frame_h: if tv.frame_h == 0 {
                1
            } else {
                u32::from(tv.frame_h)
            },
            delays: tv.delays.iter().map(|d| u32::from(*d)).collect(),
            target: None,
        };
        match self.view.tvs.iter_mut().find(|t| t.key == key) {
            Some(slot) => *slot = v,
            None => self.view.tvs.push(v),
        }
        self.tv_dirty = true;
    }

    /// `checkSounds`: a done chime when the bubble turns `waiting`, a permission chime when it
    /// turns `permission`, only for the viewer's own agents (SCENE-37, WIRE-53).
    ///
    /// DEV-26: ownership is the ACCOUNT id. The TypeScript compares `folderName` (an agent's
    /// owner's LOGIN id) with the viewer's DISPLAY name, so an account whose display name differs
    /// from its login id never heard its own agents. Before the identity is known every
    /// character chimes (`viewerUsername === ''` in the original).
    fn check_sounds(&mut self, id: i32, cs: &CharacterSync, out: &mut Vec<SceneIntent>) {
        let prev = self.prev_bubble.get(&id).cloned().unwrap_or_default();
        let mine = self.my_user_id.is_empty() || cs.folder_name == self.my_user_id;
        if mine && prev != "waiting" && cs.bubble == "waiting" {
            out.push(SceneIntent::Cue(SoundCue::DoneChime));
        }
        if mine && prev != "permission" && cs.bubble == "permission" {
            out.push(SceneIntent::Cue(SoundCue::PermissionChime));
        }
        self.prev_bubble.insert(id, cs.bubble.clone());
    }

    /// The viewer's default zoom, for callers that draw before the first layout.
    pub fn default_zoom() -> f64 {
        DEFAULT_ZOOM
    }
}

fn blank_char(id: i32, cs: &CharacterSync) -> CharacterView {
    CharacterView {
        id,
        pawn: Pawn::at(cs.x, cs.y),
        dir: Direction::Down,
        state: None,
        pose: CharacterPose::Idle,
        controller: ControllerKind::None,
        skin: String::new(),
        is_active: false,
        reading: false,
        bubble_type: None,
        bubble_timer: 0.0,
        warp: WarpClock::default(),
        warp_style: None,
        helmet: String::new(),
        is_subagent: false,
        afk: false,
        work_status: String::new(),
        voice_channel: String::new(),
        folder_name: String::new(),
        team_name: String::new(),
        agent_name: String::new(),
        is_team_lead: false,
        input_tokens: 0,
        output_tokens: 0,
        activity: String::new(),
        clock: CharClock::default(),
        is_self: false,
    }
}

/// `applyChar`: copies the synced fields with the conversions of scene.md 3.5 and the
/// matrix-effect re-seed rule (3.11). Returns whether the synced `dir` was out of range.
fn apply_char(rc: &mut CharacterView, cs: &CharacterSync, me: Option<i32>) -> bool {
    rc.pawn.retarget(cs.x, cs.y);
    let (dir, bad) = Direction::from_synced(cs.dir);
    rc.dir = dir;
    rc.state = CharacterState::parse(&cs.state);
    rc.pose = CharacterPose::parse(&cs.pose).unwrap_or(CharacterPose::Idle);
    rc.skin = cs.skin.clone();
    rc.is_active = cs.is_active;
    rc.reading = cs.reading;
    rc.bubble_type = (!cs.bubble.is_empty()).then(|| cs.bubble.clone());
    rc.bubble_timer = cs.bubble_timer;
    // Re-seeded whenever the effect CHANGES, not only when it starts from nothing: a warp is a
    // despawn followed by a spawn within one tick and never passes through null.
    rc.warp.on_patch(
        WarpPhase::from_synced(&cs.matrix_effect),
        cs.matrix_effect_timer,
    );
    rc.warp_style = (!cs.warp_style.is_empty()).then(|| cs.warp_style.clone());
    rc.helmet = cs.helmet.clone();
    rc.is_subagent = cs.is_subagent;
    rc.controller = ControllerKind::from_synced(cs.controller);
    rc.afk = cs.afk;
    rc.work_status = cs.work_status.clone();
    rc.voice_channel = cs.voice_channel.clone();
    rc.folder_name = cs.folder_name.clone();
    rc.team_name = cs.team_name.clone();
    rc.agent_name = cs.agent_name.clone();
    rc.is_team_lead = cs.is_team_lead;
    rc.input_tokens = cs.input_tokens;
    rc.output_tokens = cs.output_tokens;
    rc.activity = cs.activity.clone();
    rc.is_self = me == Some(rc.id);
    bad
}

fn apply_pet(rp: &mut PetView, ps: &PetSync) -> bool {
    rp.pawn.retarget(ps.x, ps.y);
    rp.kind = PetKind::from_synced(ps.kind);
    rp.variant = ps.variant;
    let (dir, bad) = Direction::from_synced(ps.dir);
    rp.dir = dir;
    rp.state = PetState::parse(&ps.state).unwrap_or(PetState::Idle);
    rp.frame = ps.frame;
    rp.effect = (!ps.effect.is_empty()).then(|| ps.effect.clone());
    rp.effect_timer = ps.effect_timer;
    rp.rest_lift = ps.rest_lift;
    rp.scuffle_partner = (ps.scuffle_partner_id != 0).then_some(ps.scuffle_partner_id);
    bad
}

/// `applyKart`: hundredths to radians and laps, the snapshot stamped on EVERY patch that carries
/// this kart (a repeated position is still a fresh statement about where it is).
fn apply_kart(rk: &mut KartView, ks: &KartSync, now_ms: f64) {
    rk.snap = KartSnap {
        tx: ks.x,
        ty: ks.y,
        vx: f64::from(ks.vx),
        vy: f64::from(ks.vy),
        heading: f64::from(ks.heading) / 100.0,
        snap_at_ms: now_ms,
    };
    rk.driver_id = ks.driver_id;
    rk.lap = u32::from(ks.lap);
    rk.gate = u32::from(ks.gate);
    rk.finished = ks.finished;
    rk.sliding = ks.sliding;
    rk.place = u32::from(ks.place);
    rk.last_lap_ms = ks.last_lap_ms;
    rk.best_lap_ms = ks.best_lap_ms;
    rk.total_ms = ks.total_ms;
    rk.art = ks.art;
    rk.wrong_way = ks.wrong_way;
    rk.progress = f64::from(ks.progress) / 100.0;
    rk.owner_id = ks.owner_id;
    rk.item = ks.item;
    rk.shield_tenths = ks.shield_tenths;
    rk.rescued = ks.rescued;
}

/// `Number(key)` of a map key: a key that is not a whole number is not an entity.
fn parse_key(key: &str) -> Option<i32> {
    key.parse::<i32>().ok()
}

/// A pawn at its target and already placed (`x = tx` at add, so a retarget does not move it).
fn placed(x: f64, y: f64) -> Pawn {
    let mut p = Pawn::at(x, y);
    p.step(0.0);
    p
}
