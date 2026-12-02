//! The race model, the race sound edges and the HUD actions (SCENE-50, SCENE-52, SCENE-53 driver).
//!
//! The model is assembled from synced state exactly as scene.md 3.17 says. The race sound is
//! synthesis owned by pa-audio; what lives here is the DRIVER: which frame asks for which note
//! (the engine every frame while driving, a beep per lamp, the flag on the first finished frame)
//! and every exit that must silence it, because a continuous tone has no natural end.

use crate::Scene;
use crate::intent::{SceneIntent, SoundCue};
use crate::view::{RaceModel, RaceOwn, RaceSetupModel};
use pa_shared::enums::ControllerKind;
use pa_shared::race::{
    HudKart, KART_SPECS, RacePhase, difficulty_name, drivers, lights, toggled_gadgets,
};
use pa_wire::{ClientMsg, RaceSetup};

/// `KART_MAX_SPEED_PX_PER_SEC`: the top speed the engine note scales against.
pub const KART_TOP_SPEED: f64 = 320.0;

/// The patch rate: the factor between a per-patch distance and a speed in px/s.
const PATCH_HZ: f64 = 20.0;

/// The edges of the race sound driver.
#[derive(Debug, Clone)]
pub struct RaceSoundState {
    /// An engine note is sounding (`engine !== null`).
    pub(crate) engine_running: bool,
    /// The lamp count last beeped for; -1 outside a countdown.
    pub(crate) last_lit: i32,
    /// Whether the green was already beeped for (DEV-SCENE-2).
    pub(crate) last_go: bool,
    /// `mine.finished` on the previous frame.
    pub(crate) last_finished: bool,
    /// The previous SYNCED position of my kart (`soundPrev`).
    pub(crate) sound_prev: Option<(f64, f64)>,
}

impl Default for RaceSoundState {
    fn default() -> Self {
        Self {
            engine_running: false,
            last_lit: -1,
            last_go: false,
            last_finished: false,
            sound_prev: None,
        }
    }
}

/// A race HUD action (scene.md 3.19): what the race panel's buttons do.
#[derive(Debug, Clone, PartialEq)]
pub enum RaceAction {
    /// `raceStart`.
    Start,
    /// `raceStop`.
    Stop,
    /// `raceSetup {laps: current + delta}` (the HUD sends `-1` or `+1`).
    Laps(i32),
    /// `raceSetup {bots: current + delta}`.
    Bots(i32),
    /// `raceSetup {difficulty}`.
    Difficulty(String),
    /// `raceSetup {countdownSec}`.
    Countdown(u32),
    /// `setKartSpec {spec}`, mirrored locally when the id is known.
    Kart(String),
    /// `raceSetup {gadgets: [...]}` with this kind toggled.
    Gadget(u32),
    /// The speaker: never a race message, flips the sound setting.
    Sound,
}

impl Scene {
    /// The race HUD model, or `None` in a zone with no track where nobody has started anything
    /// (the HUD then draws nothing at all rather than a row of zeroes).
    pub fn race_model(&self) -> Option<RaceModel> {
        let race = &self.view.race;
        let phase = RacePhase::of(f64::from(race.phase));
        let mine = self.my_kart_index().and_then(|id| self.view.karts.get(id));
        if phase == RacePhase::Idle && mine.is_none() && race.grid_slots == 0 {
            return None;
        }
        let (lit, go) = lights(phase, f64::from(race.timer_ms));
        let hud_karts: Vec<HudKart> = self
            .view
            .karts
            .values()
            .filter(|k| k.driver_id != 0)
            .map(|k| {
                let who = self.view.characters.get(k.driver_id);
                HudKart {
                    driver_id: k.driver_id as u32,
                    label: who.map(Scene::character_label).unwrap_or_default(),
                    place: k.place,
                    lap: k.lap,
                    total_ms: k.total_ms,
                    best_lap_ms: k.best_lap_ms,
                    progress: (k.progress * 100.0).round() as u32,
                    driver_is_bot: who.map(|c| c.controller == ControllerKind::Racer),
                }
            })
            .collect();
        let me = self.view.my_player_id.unwrap_or(0) as u32;
        Some(RaceModel {
            phase,
            timer_ms: race.timer_ms,
            laps: u32::from(race.laps),
            sprint: race.sprint,
            setup: RaceSetupModel {
                laps: u32::from(race.setup_laps),
                bots: u32::from(race.setup_bots),
                countdown_sec: u32::from(race.setup_countdown),
                difficulty: difficulty_name(Some(u32::from(race.setup_difficulty))),
            },
            grid_slots: u32::from(race.grid_slots),
            humans_in_karts: pa_shared::race::humans_in_karts(&hud_karts),
            here: self.view.my_player_id.is_some(),
            sound: self.view.sound_on,
            kart_spec: self.view.my_kart_spec.clone(),
            gadgets: u32::from(race.setup_gadgets),
            entries: u32::from(race.entries),
            lit,
            go,
            final_lap: race.final_lap,
            record_lap_ms: race.record_lap_ms,
            record_lap_by: race.record_lap_by.clone(),
            record_race_ms: race.record_race_ms,
            record_race_by: race.record_race_by.clone(),
            // DEV-25: the kart's progress is already laps (wire / 100); the TypeScript divided it
            // by 100 AGAIN here, so a car halfway round a one-stage sprint showed `Stage 1%`.
            own: mine.map(|k| RaceOwn {
                lap: k.lap,
                progress: k.progress,
                place: k.place,
                last_lap_ms: k.last_lap_ms,
                best_lap_ms: k.best_lap_ms,
                wrong_way: k.wrong_way,
                item: k.item,
                shield_sec: f64::from(k.shield_tenths) / 10.0,
                rescued: k.rescued,
            }),
            drivers: drivers(&hud_karts, me),
        })
    }

    /// `updateRaceOverlay()`: builds the model, then drives the sound from it. Runs before the
    /// idle gate on every frame, because the setup panel is used while nothing moves.
    pub(crate) fn update_race_overlay(&mut self) {
        let model = self.race_model();
        self.update_race_sound(model.as_ref());
        self.view.race_model = model;
    }

    /// `updateRaceSound(model)`. Silent (and reset) with no kart, no model or sound off.
    fn update_race_sound(&mut self, m: Option<&RaceModel>) {
        let mine = self.my_kart_index().and_then(|id| self.view.karts.get(id));
        let (Some(mine), Some(m)) = (mine, m) else {
            self.silence_race_into_deferred();
            return;
        };
        if !self.view.sound_on {
            self.silence_race_into_deferred();
            return;
        }
        // Speed from the interpolated positions, which is what the eye sees: the wire carries a
        // velocity but the sound follows the picture. `moved * 20` stands in for speed between
        // patches (frames where no patch arrived have a zero patch distance).
        let (tx, ty) = (mine.snap.tx, mine.snap.ty);
        let (px, py) = self.race_sound.sound_prev.unwrap_or((tx, ty));
        let speed = (tx - px).hypot(ty - py) * PATCH_HZ;
        let moved = (mine.x() - tx).hypot(mine.y() - ty);
        let sliding = mine.sliding;
        let finished = mine.finished;
        let place = mine.place;
        self.race_sound.sound_prev = Some((tx, ty));
        self.race_sound.engine_running = true;
        let mut cues = vec![SceneIntent::Cue(SoundCue::EngineUpdate {
            speed: speed.max(moved * PATCH_HZ),
            top: KART_TOP_SPEED,
            sliding,
        })];
        let s = &mut self.race_sound;
        // DEV-SCENE-2: the edge is the pair (lamps, green). The TypeScript compares the lamp count
        // alone, and the third red lamp and the green both read `lit == 3`, so its high "go" note
        // never sounded when the countdown ran its course.
        if m.phase == RacePhase::Countdown
            && (i64::from(m.lit) != i64::from(s.last_lit) || m.go != s.last_go)
        {
            s.last_lit = m.lit as i32;
            s.last_go = m.go;
            if m.lit > 0 {
                cues.push(SceneIntent::Cue(SoundCue::LightsBeep { go: m.go }));
            }
        }
        if m.phase != RacePhase::Countdown {
            s.last_lit = -1;
            s.last_go = false;
        }
        if finished && !s.last_finished {
            cues.push(SceneIntent::Cue(SoundCue::FinishChime {
                winner: place == 1,
            }));
        }
        s.last_finished = finished;
        self.deferred.extend(cues);
    }

    fn silence_race_into_deferred(&mut self) {
        let mut v = Vec::new();
        self.silence_race(&mut v);
        self.deferred.extend(v);
    }

    /// `silenceRace()`: stop the engine and forget the edges. Runs on every exit: the socket
    /// leaving, the window hidden, the speaker toggled off, no kart.
    ///
    /// Unlike the TypeScript it also forgets the previous position, so getting in again far from
    /// where the engine last ran does not start with a speed spike (DEV-SCENE-1).
    pub fn silence_race(&mut self, out: &mut Vec<SceneIntent>) {
        if self.race_sound.engine_running {
            out.push(SceneIntent::Cue(SoundCue::EngineStop));
        }
        self.race_sound = RaceSoundState::default();
    }

    /// The window was hidden (`visibilitychange` hidden): a continuous tone must not outlive the
    /// render loop that would stop it.
    pub fn on_hidden(&mut self) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        self.silence_race(&mut out);
        out
    }

    /// What a race HUD button does (scene.md 3.19). The values are sent unclamped: the server
    /// clamps, the HUD only disables the buttons at the bounds.
    pub fn race_action(&mut self, a: RaceAction) -> Vec<SceneIntent> {
        let race = self.view.race.clone();
        let setup = |f: &dyn Fn(&mut RaceSetup)| {
            let mut s = RaceSetup::default();
            f(&mut s);
            SceneIntent::Send(ClientMsg::RaceSetup(s))
        };
        match a {
            RaceAction::Start => vec![SceneIntent::Send(ClientMsg::RaceStart)],
            RaceAction::Stop => vec![SceneIntent::Send(ClientMsg::RaceStop)],
            RaceAction::Laps(d) => {
                let v = i32::from(race.setup_laps) + d;
                vec![setup(&|s| s.laps = Some(v))]
            }
            RaceAction::Bots(d) => {
                let v = i32::from(race.setup_bots) + d;
                vec![setup(&|s| s.bots = Some(v))]
            }
            RaceAction::Difficulty(d) => vec![setup(&|s| s.difficulty = Some(d.clone()))],
            RaceAction::Countdown(n) => vec![setup(&|s| s.countdown_sec = Some(n as i32))],
            RaceAction::Kart(id) => {
                // The choice is this viewer's own and comes back on no patch: mirrored locally
                // when the id is one of ours; the server decides what it means.
                if KART_SPECS.iter().any(|k| k.id == id) {
                    self.view.my_kart_spec = id.clone();
                }
                vec![SceneIntent::Send(ClientMsg::SetKartSpec(id))]
            }
            RaceAction::Gadget(kind) => {
                let list: Vec<i32> = toggled_gadgets(u32::from(race.setup_gadgets), kind)
                    .into_iter()
                    .map(|k| k as i32)
                    .collect();
                vec![setup(&|s| s.gadgets = Some(list.clone()))]
            }
            RaceAction::Sound => self.toggle_sound(),
        }
    }

    /// The race HUD's speaker: flips the sound setting, silences what is playing NOW, and tells
    /// the server (stored per account like every other viewer setting).
    pub fn toggle_sound(&mut self) -> Vec<SceneIntent> {
        let mut out = Vec::new();
        self.view.sound_on = !self.view.sound_on;
        self.view.settings.sound_enabled = self.view.sound_on;
        if !self.view.sound_on {
            self.silence_race(&mut out);
        }
        out.push(SceneIntent::Send(ClientMsg::SetSoundEnabled(
            self.view.sound_on,
        )));
        out.push(SceneIntent::SettingsApplied);
        out
    }
}
