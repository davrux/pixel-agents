//! The per-frame update order (SCENE-60) as pa-motion's [`Hooks`]: steps 1 to 10 run on every
//! frame including idle ones, step 12 only past the idle gate.
//!
//! Karts interpolate BEFORE the camera that follows one (otherwise the camera lags the drawn kart
//! by a frame, which reads as the kart vibrating against a still screen). The kart prompt and the
//! race overlay run before the gate on purpose: the setup panel is used while standing still.

use crate::Scene;
use crate::intent::SceneIntent;
use pa_motion::camera::{DriveInput, FrameInput};
use pa_motion::clock::{GameClock, VirtualStep};
use pa_motion::frame::Hooks;
use pa_motion::interp::ease_k;
use pa_shared::pose::pose_playback_length;

impl Scene {
    /// Intents raised inside a frame (engine notes, lamp beeps, the flag): drain them after
    /// every [`pa_motion::frame::Loop::run`].
    pub fn take_intents(&mut self) -> Vec<SceneIntent> {
        std::mem::take(&mut self.deferred)
    }

    /// One ungated frame on the game clock: [`Hooks::pre`] then [`Hooks::sync`] with the
    /// overlays. For tests and headless drivers; the app runs frames through
    /// [`pa_motion::frame::Loop`], which gates the second half by the idle machine.
    pub fn tick(&mut self, clock: &GameClock) {
        let step = VirtualStep {
            index: clock.steps,
            delta_ms: clock.delta_ms,
            game_ms: clock.now_ms,
            wall_ms: self.now_ms,
        };
        self.pre(&step);
        self.sync(&step, true);
    }

    /// Interpolates every kart on the step's clock and returns the drive-camera inputs.
    fn interpolate_karts(&mut self, step: &VirtualStep) {
        for k in self.view.karts.values_mut() {
            k.drawn.step(&k.snap, step.wall_ms, step.delta_ms);
        }
    }

    /// The viewer's driven kart as the camera wants it (`drivePose` inputs).
    fn drive_input(&self) -> Option<DriveInput> {
        let k = self
            .my_kart_index()
            .and_then(|id| self.view.karts.get(id))?;
        Some(DriveInput {
            x: k.x(),
            y: k.y(),
            draw_heading: k.draw_heading(),
            vx: k.snap.vx,
            vy: k.snap.vy,
        })
    }
}

impl Hooks for Scene {
    /// Steps 1-10. Returns `busy = sceneBusy(now) || furnitureRebuilt || tvChanged`.
    fn pre(&mut self, step: &VirtualStep) -> bool {
        // Nothing is drawn while the loading phase is fetching: keep the loop awake and do
        // nothing (update() returns before any bookkeeping).
        if self.loading {
            return true;
        }
        self.now_ms = self.now_ms.max(step.wall_ms);
        // 1. karts, 2-4. camera (bounds when driving flipped, drive zoom, follow)
        self.interpolate_karts(step);
        let driving = self.drive_input();
        self.was_driving = driving.is_some();
        let input = FrameInput {
            dt_s: step.delta_ms / 1000.0,
            kart: driving,
            player: self.player_position(self.view.my_player_id),
            player_id: self.view.my_player_id.map(i64::from),
            follow_enabled: self.view.settings.camera_follow,
        };
        self.view.camera.update(&input);
        self.view.camera.pre_render();
        // 5. portal picker closes once the avatar leaves the tile
        if let Some(tile) = self.view.portal_picker.as_ref().and_then(|p| p.tile) {
            let on_tile = self
                .view
                .my_player_id
                .and_then(|id| self.view.characters.get(id))
                .is_some_and(|me| {
                    (me.tx() / 16.0).floor() as i32 == tile.0
                        && (me.ty() / 16.0).floor() as i32 == tile.1
                });
            if !on_tile {
                self.view.portal_picker = None;
            }
        }
        // 6. furniture rebuild; the flag clears only when the rebuild ran
        let rebuilt = self.furniture_dirty && self.rebuild_furniture();
        if rebuilt {
            self.furniture_dirty = false;
        }
        // 7. televisions follow the map AND the synced pictures
        let tv_changed = rebuilt || self.tv_dirty;
        if tv_changed {
            self.tv_dirty = false;
            self.refresh_tvs();
        }
        // 8. kart prompt, 9. race overlay (both before the idle gate)
        self.update_kart_prompt();
        self.update_race_overlay();
        // 10. busy
        let now = self.now_ms;
        let animated = self.has_animated_furniture();
        let tv_animating = self
            .view
            .tvs
            .iter()
            .any(|t| t.target.is_some() && t.delays.len() > 1);
        let tooltip_visible = self.tooltip_dirty();
        let b = &mut self.busy_inputs;
        b.clear_entities();
        b.portal_picker_open = self
            .view
            .portal_picker
            .as_ref()
            .is_some_and(|p| p.tile.is_some());
        b.animated_furniture = animated;
        b.tv_animating = tv_animating;
        b.tooltip_visible = tooltip_visible;
        b.bubble_until_ms = None;
        for bub in &self.view.bubbles {
            b.note_bubble(bub.until_ms);
        }
        for ch in self.view.characters.values() {
            b.note_character(&ch.pawn, &ch.warp, ch.bubble_type.is_some(), ch.pose);
        }
        for p in self.view.pets.values() {
            b.note_pet(&p.pawn);
        }
        b.race_phase = i64::from(self.view.race.phase);
        for k in self.view.karts.values() {
            b.note_kart(&k.drawn, &k.snap);
        }
        b.furniture_rebuilt = rebuilt;
        b.tv_changed = tv_changed;
        self.view.busy_reason = b.busy_reason(now);
        b.busy(now)
    }

    /// Step 12: character and pet interpolation, matrix timers and animation clocks, then the
    /// overlays when their 20 Hz cadence is due (always on the frame motion stopped).
    fn sync(&mut self, step: &VirtualStep, overlay_due: bool) {
        if self.loading {
            return;
        }
        let k = ease_k(step.delta_ms);
        let templates = &self.view.templates;
        let columns = &self.sheet_columns;
        for ch in self.view.characters.values_mut() {
            ch.pawn.step(k);
            // The matrix effect advances locally for a smooth sweep; the server starts and ends it.
            ch.warp.tick(step.delta_ms);
            // The frame phase is cosmetic and timed here; the length comes from the spec, not from
            // built sprites (the client holds no pixels).
            let pose = ch.pose;
            let skin = &ch.skin;
            ch.clock.tick(pose, step.delta_ms, || {
                let spec = templates.skin_spec(skin);
                let available = columns
                    .get(skin)
                    .copied()
                    .unwrap_or_else(|| spec.frame_count());
                pose_playback_length(Some(spec), pose.as_str(), available)
            });
        }
        for p in self.view.pets.values_mut() {
            p.pawn.step(k);
        }
        if overlay_due {
            self.update_overlays();
        }
    }
}
