//! One zone visit's world: the scene, the art, the draw list, the clocks and the GPU, and the one
//! function that turns "something woke us" into "draw, or sleep until".
//!
//! This is the shared core of the window and of `--smoke` / `--perf-probe`. It owns no thread and
//! no socket: events are handed in ([`World::on_session_event`], [`World::on_input`]) and a frame is
//! asked for ([`World::frame`]). That is what lets the resource oracle drive the real scheduler with
//! no window.
//!
//! The frame order is ARCHITECTURE 4.1: apply events (cheap, always), advance the virtual game
//! clock through `pa_motion::frame::Loop` (which runs the scene's update order and the idle
//! gate), rebuild the draw list, upload the dirty atlas rectangles, draw. A frame nothing asked
//! for is not drawn, and a settled world has no deadline at all (D6).

use std::time::{Duration, Instant};

use pa_assets::{ArtEvent, ArtNet, ArtStore, AssetBridge, SharedWaits, TvLayer};
use pa_drawlist::{Clocks, DrawBuilder, NextChange};
use pa_kit::TextHost;
use pa_motion::clock::STEP_MS;
use pa_motion::frame::Loop;
use pa_motion::idle::WakeSource;
use pa_motion::sched::{FrameScheduler, Inputs, instant_at};
use pa_net::{SessionEvent, StateMirror};
use pa_render::{Camera, DisplayList, FrameStats};
use pa_scene::{InputEvent, Scene, SceneIntent};
use pa_shared::cadence::{Animated, pose_frame_ms};
use pa_shared::pose::pose_playback_length;
use pa_wire::DecodeReport;

use crate::gpuworld::GpuWorld;

/// How a frame came about, for the perf overlay and the oracle.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameReport {
    /// A frame was drawn.
    pub drew: bool,
    /// The renderer's counters for it.
    pub stats: FrameStats,
    /// Virtual game steps the clock ran.
    pub steps: u32,
}

/// Counters that outlive a frame (the resource oracle prints them).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Counters {
    /// Frames drawn since the visit started.
    pub frames: u64,
    /// Draw-list builds.
    pub builds: u64,
    /// Wakes that ended in no frame.
    pub idle_wakes: u64,
    /// Total CPU spent drawing, ms.
    pub draw_cpu_ms: f64,
    /// Decode reports seen.
    pub decode_reports: u64,
    /// Bytes of decoded pixels the art store gave back after loading (see [`RELEASE_AFTER`]).
    pub released_bytes: usize,
    /// Draws that were not rate-limited (input, messages, art, resize, effects, the own camera).
    pub hard_draws: u64,
    /// Wakes whose draw the 30 fps figure gate postponed.
    pub gated: u64,
}

/// The world of one zone visit.
pub struct World {
    /// The GPU.
    pub gpu: GpuWorld,
    /// The shared text system (egui's [`TextHost`] owns it; the draw list borrows it per build).
    pub text: TextHost,
    /// The scene (owns the camera).
    pub scene: Scene,
    /// The virtual game clock, the idle machine and the overlay cadence.
    pub lp: Loop,
    /// The art of this visit.
    pub art: ArtStore,
    /// The draw-list builder.
    pub draw: DrawBuilder,
    /// The last display list.
    pub list: DisplayList,
    /// The asset message path, once a network is attached.
    pub bridge: Option<AssetBridge>,
    /// What the loading phase waits for.
    pub waits: SharedWaits,
    /// Television pictures.
    pub tv: Option<TvLayer>,
    /// Set when the loading phase has fetched its art (the scene draws nothing before).
    pub loading: bool,
    /// Counters.
    pub counters: Counters,
    origin: Instant,
    dirty: bool,
    /// A draw is owed for a reason that may wait for the figure-rate gate (a room patch that
    /// moved figures, or a draw the gate deferred).
    soft: bool,
    /// Wall ms of the last draw (the figure-rate gate).
    last_draw_ms: Option<f64>,
    /// When the decoded art of this visit is given back (loading end + [`RELEASE_AFTER`]).
    release_at: Option<Instant>,
    /// The `pa-mem` thread, asked for a pass once the decoded art has been released so that the
    /// freed pages go back to the system.
    pub upkeep: Option<pa_platform::memory::UpkeepHandle>,
    last_next: NextChange,
    scheduler: FrameScheduler,
    size: (u32, u32),
}

/// How long after the loading phase ends the decoded art is released: long enough for the first
/// drawn frames (pet and character poses, furniture animation) to have been cut into atlas pages
/// from the decoded sheets, short enough that the peak of decoded sheets does not stay resident.
const RELEASE_AFTER: Duration = Duration::from_secs(15);

/// Minimum wall ms between two draws caused only by other figures' motion. 30 fps; the sleep and
/// the gate share it, and it is a hair under 33.333 so a wake at the deadline is never gated again
/// by clock rounding (which would spin once more for nothing). 20 fps was seen to step.
const FIGURE_FRAME_MS: f64 = 33.0;

impl World {
    /// A world for `zone` at `size` CSS px.
    pub fn new(
        gpu: GpuWorld,
        text: TextHost,
        zone: &str,
        size: (u32, u32),
        origin: Instant,
    ) -> World {
        let art = ArtStore::new();
        let mut draw = text.with_system(|t| DrawBuilder::new(&art, t));
        draw.set_texture_host(gpu.host());
        let mut scene = Scene::with_config(
            zone,
            pa_scene::SceneConfig {
                view_size: Some((f64::from(size.0), f64::from(size.1))),
                ..Default::default()
            },
        );
        scene.set_loading(true);
        World {
            gpu,
            text,
            scene,
            lp: Loop::default(),
            art,
            draw,
            list: DisplayList::default(),
            bridge: None,
            waits: SharedWaits::new(),
            tv: None,
            loading: true,
            counters: Counters::default(),
            origin,
            dirty: true,
            soft: false,
            last_draw_ms: None,
            release_at: None,
            upkeep: None,
            last_next: NextChange::default(),
            scheduler: FrameScheduler::default(),
            size,
        }
    }

    /// RENDER-52: the old visit is dropped and a new one starts empty (zone travel, reconnect and
    /// re-sign-in all replace `reloadApp()` with this). The window, the GPU device, the text system
    /// and the network attachment stay.
    pub fn restart_visit(&mut self, zone: &str) -> Vec<SceneIntent> {
        let intents = self.scene.restart(zone);
        self.art.reset();
        self.draw.reset();
        self.gpu.reset_pages();
        self.list = DisplayList::default();
        self.waits = SharedWaits::new();
        self.bridge = None;
        self.tv = None;
        self.lp = Loop::default();
        self.loading = true;
        self.scene.set_loading(true);
        self.dirty = true;
        self.last_next = NextChange::default();
        self.counters = Counters::default();
        self.release_at = None;
        self.soft = false;
        self.last_draw_ms = None;
        intents
    }

    /// Gives the art store its network and builds the asset bridge and the television layer on it.
    /// `notify` is told about every [`ArtEvent`] from any thread (it wakes the loop).
    pub fn attach_net(&mut self, net: ArtNet) {
        let bridge = AssetBridge::new(self.art.clone(), self.waits.clone(), net.clone());
        let tv = TvLayer::new(net);
        self.draw.set_tv_source(Box::new(tv.clone()));
        self.tv = Some(tv);
        self.bridge = Some(bridge);
    }

    /// What the last draw-list build said about when the picture next changes.
    pub fn last_next(&self) -> NextChange {
        self.last_next
    }

    /// The size of the world in CSS px.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Resizes the world (window resize): the offscreen target and the camera bounds.
    pub fn resize(&mut self, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == self.size {
            return;
        }
        self.size = (w, h);
        self.gpu.renderer.resize(&self.gpu.gpu, w, h);
        self.scene.resize(f64::from(w), f64::from(h));
        self.lp.wake_from(WakeSource::Resize);
        self.dirty = true;
    }

    /// Milliseconds on the application's monotonic clock.
    pub fn wall_ms(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.origin).as_secs_f64() * 1000.0
    }

    /// The instant of this visit's wall-clock zero.
    pub fn origin(&self) -> Instant {
        self.origin
    }

    /// The window became hidden (occluded, minimised, or a redraw that never arrived): the loop
    /// sleeps at once and a continuous engine tone is stopped, because the frame that would have
    /// stopped it will not run (SCENE-53, `visibilitychange`). The caller executes the intents.
    pub fn on_window_hidden(&mut self) -> Vec<SceneIntent> {
        hide_loop_and_silence(&mut self.lp, &mut self.scene)
    }

    /// The loading phase is over: the scene may draw, and the loop wakes (RENDER-08).
    pub fn loading_finished(&mut self) {
        self.loading = false;
        self.release_at = Some(Instant::now() + RELEASE_AFTER);
        self.scene.set_loading(false);
        self.lp.wake_from(WakeSource::LoadingEnd);
        self.draw.invalidate();
        self.dirty = true;
    }

    /// Applies one session event. Returns what the scene asks for and, for a decode failure, the
    /// report. `mirror` is the decoder the session task maintains.
    pub fn on_session_event(
        &mut self,
        ev: SessionEvent,
        mirror: &StateMirror,
        now: Instant,
    ) -> (Vec<SceneIntent>, Option<DecodeReport>) {
        self.scene.set_now_ms(self.wall_ms(now));
        let mut report = None;
        let intents = match ev {
            SessionEvent::State(events) => {
                self.lp.wake_from(WakeSource::StatePatch);
                // A patch arrives at 18-20 Hz at arbitrary phases; what it changes is other
                // figures' targets (and the occasional bubble), which may wait for the 30 fps gate.
                self.soft = true;
                let out = mirror
                    .with(|d| {
                        let mut v = self.scene.on_state(d.state(), &events);
                        v.extend(self.scene.on_decoder_mismatch(d.state_mismatch()));
                        v
                    })
                    .unwrap_or_default();
                // The scene knows which skins exist only once it has seen them; the art knows how
                // many columns their sheets really have.
                self.sync_sheet_columns();
                out
            }
            SessionEvent::Message(msg) => {
                self.lp.wake_from(WakeSource::RoomMessage);
                self.dirty = true;
                if let Some(b) = &self.bridge {
                    b.on_message(&msg);
                }
                self.scene.on_message(msg)
            }
            SessionEvent::DecodeReport(r) => {
                self.counters.decode_reports += 1;
                report = Some(r);
                Vec::new()
            }
            SessionEvent::Joined
            | SessionEvent::Reconnecting
            | SessionEvent::Reconnected
            | SessionEvent::JoinFailed(_)
            | SessionEvent::Closed(_)
            | SessionEvent::ServerBack
            | SessionEvent::SendRefused { .. } => Vec::new(),
        };
        (intents, report)
    }

    /// Tells the scene how many columns each used skin's sheet really has (`sheetColumns`).
    pub fn sync_sheet_columns(&mut self) {
        let skins: Vec<String> = self
            .scene
            .view()
            .characters
            .values()
            .map(|c| c.skin.clone())
            .collect();
        for s in skins {
            let cols = self.art.sheet_columns(&s);
            if cols > 0 {
                self.scene.set_sheet_columns(&s, cols);
            }
        }
    }

    /// An art event (a ref image landed, a sheet arrived, a television picture decoded).
    pub fn on_art_event(&mut self, ev: ArtEvent) {
        self.dirty = true;
        match ev {
            ArtEvent::StaticsStale => self.lp.wake_from(WakeSource::RefImage),
            ArtEvent::TvPicture => self.lp.wake_from(WakeSource::TvChange),
            ArtEvent::SheetsChanged => {
                self.sync_sheet_columns();
                self.lp.wake_from(WakeSource::RoomMessage);
            }
            ArtEvent::TilesetsAdded | ArtEvent::CatalogReloaded => {
                self.draw.invalidate();
                self.lp.wake_from(WakeSource::RoomMessage);
            }
        };
    }

    /// An input event for the scene. Wakes the loop with the source the TypeScript names.
    pub fn on_input(
        &mut self,
        ev: InputEvent,
        source: WakeSource,
        now: Instant,
    ) -> Vec<SceneIntent> {
        self.scene.set_now_ms(self.wall_ms(now));
        self.lp.wake_from(source);
        self.dirty = true;
        self.scene.on_input(ev)
    }

    /// Something changed that is not an event (the HUD asked for a repaint of the world, a resize,
    /// a focus change): draw at the next frame.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// The camera as the renderer takes it.
    pub fn render_camera(&self) -> Camera {
        let c = &self.scene.view().camera;
        Camera {
            scroll_x: c.scroll_x,
            scroll_y: c.scroll_y,
            zoom: c.zoom,
            width: self.size.0,
            height: self.size.1,
        }
    }

    /// One frame. Runs the virtual clock to `now`, and draws if the clock stepped or anything
    /// asked for a draw. Returns what happened; intents the update raised (engine notes, lamp
    /// beeps) come back in `intents`.
    pub fn frame(&mut self, now: Instant, intents: &mut Vec<SceneIntent>) -> FrameReport {
        let wall = self.wall_ms(now);
        let released = self.release_decoded_art(now);
        if released && !self.dirty && !self.soft && !self.loading {
            // The release timer is the only reason this wake happened (a patch, an input or an art
            // event would have set `dirty`). Running the loop would take a virtual step and draw a
            // frame in a world that is standing still, even with the loop awake but idle. Anything
            // else that is due is still due at the next wake, which comes at once.
            self.counters.idle_wakes += 1;
            return FrameReport::default();
        }
        self.scene.set_now_ms(wall);
        let run = self.lp.run(wall, &mut self.scene);
        intents.extend(self.scene.take_intents());
        if self.loading {
            self.counters.idle_wakes += 1;
            return FrameReport {
                steps: run.steps,
                ..Default::default()
            };
        }
        if run.steps == 0 && !self.dirty && !self.soft {
            self.counters.idle_wakes += 1;
            return FrameReport::default();
        }
        // Figure-only causes (the clock stepping, interpolation, a pose boundary, a patch) draw at
        // most every FIGURE_FRAME_MS; input, resize, art, effects and the player's own camera
        // (`dirty`, `full_rate`) never wait.
        if !self.dirty
            && !self.full_rate()
            && self
                .last_draw_ms
                .is_some_and(|last| wall - last < FIGURE_FRAME_MS)
        {
            self.soft = true;
            self.counters.gated += 1;
            self.counters.idle_wakes += 1;
            return FrameReport {
                steps: run.steps,
                ..Default::default()
            };
        }
        if self.dirty {
            self.counters.hard_draws += 1;
        }
        self.dirty = false;
        self.soft = false;
        let stats = self.draw_now(wall);
        FrameReport {
            drew: !stats.skipped,
            stats,
            steps: run.steps,
        }
    }

    /// Gives the decoded pixels of the art back once [`RELEASE_AFTER`] has passed since loading
    /// (the frames in view are packed into atlas pages by then; a later miss decodes again from the
    /// kept PNG bytes and is counted in `ArtStats::decoded_again`), then asks the upkeep thread to
    /// trim what that freed. Returns whether it released now.
    fn release_decoded_art(&mut self, now: Instant) -> bool {
        if self.release_at.is_some_and(|at| now >= at) {
            self.release_at = None;
            self.counters.released_bytes += self.art.release_decoded();
            if let Some(u) = &self.upkeep {
                u.request();
            }
            return true;
        }
        false
    }

    /// Builds the draw list and draws it into the offscreen target, whatever asked.
    pub fn draw_now(&mut self, wall_ms: f64) -> FrameStats {
        self.last_draw_ms = Some(wall_ms);
        let cam = self.render_camera();
        let clocks = Clocks {
            wall_ms,
            game_ms: self.lp.clock.now_ms,
        };
        let (art, scene, list, draw) =
            (&self.art, self.scene.view(), &mut self.list, &mut self.draw);
        let next = self
            .text
            .with_system(|t| draw.build_into(scene, art, t, &cam, &clocks, list));
        self.counters.builds += 1;
        self.last_next = next;
        self.gpu.upload(&self.art);
        let stats = self.gpu.render_offscreen(&self.list, &cam);
        self.counters.frames += 1;
        self.counters.draw_cpu_ms += stats.cpu_ms;
        stats
    }

    /// What the loop must sleep until, or `None` to block (D6). Also settles the idle machine when
    /// nothing at all wants a frame, so the next wake is the first thing that does.
    ///
    /// `hidden` is the verdict of the window (occluded, minimised or backpressure, D10): a hidden
    /// window arms nothing.
    pub fn next_deadline(
        &mut self,
        now: Instant,
        hidden: bool,
        egui_repaint: Option<Duration>,
    ) -> Option<Instant> {
        if self.loading {
            return None;
        }
        let wall = self.wall_ms(now);
        let inputs = self.scheduler_inputs(wall, hidden, None);
        let mut deadline = self.scheduler.next_deadline(now, &inputs);
        if !hidden && !self.full_rate() {
            // Figure-only wakes are not worth a frame before the gate opens: sleep until it does.
            if let Some(last) = self.last_draw_ms {
                let gate = instant_at(self.origin, last + FIGURE_FRAME_MS);
                if self.soft {
                    deadline = Some(deadline.map_or(gate, |d| d.min(gate)));
                }
                deadline = deadline.map(|d| d.max(gate));
            }
        }
        if let Some(d) = egui_repaint.filter(|_| !hidden) {
            let at = now + d;
            deadline = Some(deadline.map_or(at, |b| b.min(at)));
        }
        if deadline.is_none() && !hidden && self.scene.view().busy_reason.is_none() {
            // Nothing is moving, nothing has a cadence, nothing is on a clock: sleep until a wake.
            self.lp.settle();
        }
        // The release timer is not a frame request: it comes after the settle above, so a still
        // world still goes to sleep, and a hidden window arms nothing (it releases when shown).
        if let Some(at) = self.release_at.filter(|_| !hidden) {
            deadline = Some(deadline.map_or(at, |b| b.min(at)));
        }
        deadline
    }

    fn scheduler_inputs(&self, wall: f64, hidden: bool, egui_repaint: Option<Duration>) -> Inputs {
        let view = self.scene.view();
        let mut boundary_ms: Option<f64> = None;
        let mut take = |ms: f64| boundary_ms = Some(boundary_ms.map_or(ms, |b: f64| b.min(ms)));
        if let Some(after) = self.last_next.after {
            take(wall + after.as_secs_f64() * 1000.0);
        }
        // The draw list does not know the pose cadence of a character: it advances in pa-motion on
        // the game clock, so a typing agent's next frame is a number of virtual steps away.
        if self.lp.awake() {
            for ch in view.characters.values() {
                let ms = pose_frame_ms(Animated::Character(ch.pose));
                if ms == 0 {
                    continue;
                }
                let spec = view.templates.skin_spec(&ch.skin);
                let cols = self.art.sheet_columns(&ch.skin);
                let available = if cols > 0 { cols } else { spec.frame_count() };
                let len = pose_playback_length(Some(spec), ch.pose.as_str(), available);
                if let Some(k) =
                    ch.clock
                        .next_boundary_steps(ms, self.lp.clock.delta_ms.max(STEP_MS * 0.5), len)
                    && let Some(at) = self.lp.clock.due_wall_ms(k)
                {
                    take(at);
                }
            }
        }
        // A live bubble disappears when it expires.
        for b in &view.bubbles {
            if b.until_ms > wall {
                take(b.until_ms);
            }
        }
        let syncing = self.lp.idle.syncing();
        let (drawn, target) = self.followed();
        Inputs {
            next_boundary: boundary_ms.map(|ms| instant_at(self.origin, ms.max(wall))),
            interpolating: (self.last_next.interpolating && syncing) || self.last_next.ambient,
            effect_running: self.last_next.effect_running,
            camera_converging: syncing
                && drawn
                    .zip(target)
                    .is_some_and(|(d, t)| view.camera.follow_converging(d, t)),
            egui_repaint,
            hidden,
            frame_interval: Duration::from_micros(16_667),
            interp_interval: Duration::from_micros(33_333),
        }
    }

    /// Something of the player's own view moves, or an effect runs: draws are not rate-limited.
    fn full_rate(&self) -> bool {
        if self.last_next.effect_running {
            return true;
        }
        let (drawn, target) = self.followed();
        self.lp.idle.syncing()
            && drawn
                .zip(target)
                .is_some_and(|(d, t)| self.scene.view().camera.follow_converging(d, t))
    }

    /// The followed pawn's drawn and target positions.
    fn followed(&self) -> (Option<(f64, f64)>, Option<(f64, f64)>) {
        let view = self.scene.view();
        let Some(id) = view.my_player_id else {
            return (None, None);
        };
        let Some(c) = view.characters.get(id) else {
            return (None, None);
        };
        (Some((c.x(), c.y())), Some((c.tx(), c.ty())))
    }
}

/// What hiding the window does to the loop and the scene (see [`World::on_window_hidden`]); a free
/// function so the rule is testable without a GPU.
pub(crate) fn hide_loop_and_silence(lp: &mut Loop, scene: &mut Scene) -> Vec<SceneIntent> {
    lp.hide();
    scene.on_hidden()
}

#[cfg(test)]
mod tests;
