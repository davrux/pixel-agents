//! The busy / idle / sleep machine of the render loop (RENDER-46, SCENE-62, SHAREDLOGIC-37, UI-74)
//! as an observable, and the 20 Hz overlay cadence (SCENE-63).
//!
//! The TypeScript counts FRAMES: `idleFrames` resets to 0 on a busy frame and increments otherwise;
//! past [`IDLE_GRACE_FRAMES`] (6) the per-frame entity sync is skipped; at
//! [`SLEEP_AFTER_IDLE_FRAMES`] (120) the loop sleeps. Native counts the same virtual frames (the
//! game clock of [`crate::clock`] runs them), which is why the traces are tick-exact; the
//! application may fast-forward a world it knows is settled with [`IdleMachine::settle`], which is
//! the "count time instead" option scene.md 4.1 allows.
//!
//! Which things make a scene busy is `sceneBusy` (`OfficeScene.ts:2748-2777`), implemented here as
//! [`scene_busy`] over a [`BusyInputs`] with one field per clause. The scene fills it per frame
//! (the `note_*` methods fold each entity in, using `interp::Pawn::moving`, `interp::Kart::moving`
//! and a character's pose cadence through `pa_shared::cadence`) and hands the answer to
//! [`IdleMachine::frame`].

use crate::anim::WarpClock;
use crate::interp::{Kart, KartSnap, Pawn};
use pa_shared::cadence::{Animated, pose_frame_ms};
use pa_shared::enums::CharacterPose;

/// Keep syncing this many frames after the last busy one (`IDLE_GRACE_FRAMES`).
pub const IDLE_GRACE_FRAMES: u32 = 6;
/// Put the loop to sleep at this many idle frames (`SLEEP_AFTER_IDLE_FRAMES`).
pub const SLEEP_AFTER_IDLE_FRAMES: u32 = 120;
/// DOM overlays (tooltip, labels, bubbles) run at most this often, ms (`OVERLAY_INTERVAL_MS`).
pub const OVERLAY_INTERVAL_MS: f64 = 50.0;

/// One clause of `sceneBusy`, in the order the TypeScript tests them (scene.md 4.2), then the two
/// frame-level reasons that join them in `busy = sceneBusy(now) || furnitureRebuilt || tvChanged`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusyReason {
    /// 1. A portal picker is open.
    PortalPicker,
    /// 2. Any furniture piece is animated.
    AnimatedFurniture,
    /// 3. A television picture is animating.
    AnimatingTv,
    /// 4. The tooltip is visible (hovered or selected character).
    Tooltip,
    /// 5. A chat or furniture bubble with `until > now`.
    LiveBubble,
    /// 6a. A character more than 0.4 px from its target on either axis.
    CharacterMoving,
    /// 6b. A character with a warp (matrix) effect.
    CharacterWarp,
    /// 6c. A character showing a bubble type (waiting, permission).
    CharacterBubbleType,
    /// 6d. A character whose pose has a frame cadence (a seated typing agent).
    CharacterPoseCadence,
    /// 7. A pet more than 0.4 px from its target.
    PetMoving,
    /// 8. The synced race phase index is not 0.
    RacePhase,
    /// 9. A kart more than 0.4 px off its snapshot, or turning (`|drawHeading - heading| > 0.02`).
    KartMoving,
    /// Furniture was rebuilt this frame.
    FurnitureRebuilt,
    /// A television was added, changed or removed this frame.
    TvChanged,
}

/// Everything `sceneBusy` reads, one field per clause. Build a fresh one per frame (or reuse and
/// [`BusyInputs::clear_entities`] the entity flags), fold each entity in with the `note_*` methods,
/// and ask [`scene_busy`] (clauses only) or [`BusyInputs::busy`] (clauses plus the two frame-level
/// reasons). The decision of what is busy lives here and nowhere else, so a clause cannot be
/// forgotten by the scene that feeds it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BusyInputs {
    /// 1. `portalPicker` is open.
    pub portal_picker_open: bool,
    /// 2. `view.hasAnimatedFurniture()`.
    pub animated_furniture: bool,
    /// 3. `tvLayer.animating()`.
    pub tv_animating: bool,
    /// 4. The tooltip is visible. Native keeps the visible result of a selection tooltip but the
    ///    scene may pass `true` only while its anchor or content changes (scene.md 4.2 note).
    pub tooltip_visible: bool,
    /// 5. The latest `until` (ms on the frame clock) among live chat/furniture bubbles.
    pub bubble_until_ms: Option<f64>,
    /// 6a. Some character is displaced from its target by more than 0.4 px.
    pub character_moving: bool,
    /// 6b. Some character has a matrix effect.
    pub character_warp: bool,
    /// 6c. Some character has a bubble type.
    pub character_bubble_type: bool,
    /// 6d. Some character's pose has a frame cadence above 0.
    pub character_pose_cadence: bool,
    /// 7. Some pet is displaced from its target by more than 0.4 px.
    pub pet_moving: bool,
    /// 8. The synced race phase index (0 is no race).
    pub race_phase: i64,
    /// 9. Some kart is displaced or turning.
    pub kart_moving: bool,
    /// The furniture list was rebuilt this frame (`furnitureRebuilt`).
    pub furniture_rebuilt: bool,
    /// A television changed this frame (`tvChanged`).
    pub tv_changed: bool,
}

impl BusyInputs {
    /// Folds in one bubble's `until` (`until > now` keeps the scene busy: only the latest matters).
    pub fn note_bubble(&mut self, until_ms: f64) {
        self.bubble_until_ms = Some(match self.bubble_until_ms {
            Some(u) if u >= until_ms => u,
            _ => until_ms,
        });
    }

    /// Folds in one character (clause 6). `pose` is `ch.pose ?? 'idle'`.
    pub fn note_character(
        &mut self,
        pawn: &Pawn,
        warp: &WarpClock,
        has_bubble_type: bool,
        pose: CharacterPose,
    ) {
        self.character_moving |= pawn.moving();
        self.character_warp |= warp.effect.is_some();
        self.character_bubble_type |= has_bubble_type;
        self.character_pose_cadence |= pose_frame_ms(Animated::Character(pose)) > 0;
    }

    /// Folds in one pet (clause 7). A pet's frame cadence does NOT keep the scene busy: pets only
    /// wake the loop through patches.
    pub fn note_pet(&mut self, pawn: &Pawn) {
        self.pet_moving |= pawn.moving();
    }

    /// Folds in one kart (clause 9).
    pub fn note_kart(&mut self, kart: &Kart, snap: &KartSnap) {
        self.kart_moving |= kart.moving(snap);
    }

    /// Resets the per-entity flags (clauses 6, 7 and 9) before the scene folds its entities in again,
    /// leaving the clauses the scene sets directly alone.
    pub fn clear_entities(&mut self) {
        self.character_moving = false;
        self.character_warp = false;
        self.character_bubble_type = false;
        self.character_pose_cadence = false;
        self.pet_moving = false;
        self.kart_moving = false;
    }

    /// The first clause that holds at `now_ms`, in the TypeScript's order, `None` if the scene is not
    /// busy. Excludes the two frame-level reasons; see [`BusyInputs::busy_reason`].
    pub fn scene_reason(&self, now_ms: f64) -> Option<BusyReason> {
        let table = [
            (self.portal_picker_open, BusyReason::PortalPicker),
            (self.animated_furniture, BusyReason::AnimatedFurniture),
            (self.tv_animating, BusyReason::AnimatingTv),
            (self.tooltip_visible, BusyReason::Tooltip),
            (
                self.bubble_until_ms.is_some_and(|u| u > now_ms),
                BusyReason::LiveBubble,
            ),
            (self.character_moving, BusyReason::CharacterMoving),
            (self.character_warp, BusyReason::CharacterWarp),
            (self.character_bubble_type, BusyReason::CharacterBubbleType),
            (
                self.character_pose_cadence,
                BusyReason::CharacterPoseCadence,
            ),
            (self.pet_moving, BusyReason::PetMoving),
            (self.race_phase != 0, BusyReason::RacePhase),
            (self.kart_moving, BusyReason::KartMoving),
        ];
        table.into_iter().find(|(on, _)| *on).map(|(_, r)| r)
    }

    /// The first reason this frame is busy: a clause, then `furnitureRebuilt`, then `tvChanged`.
    pub fn busy_reason(&self, now_ms: f64) -> Option<BusyReason> {
        self.scene_reason(now_ms)
            .or(self
                .furniture_rebuilt
                .then_some(BusyReason::FurnitureRebuilt))
            .or(self.tv_changed.then_some(BusyReason::TvChanged))
    }

    /// `sceneBusy(now) || furnitureRebuilt || tvChanged`: what [`IdleMachine::frame`] is fed.
    pub fn busy(&self, now_ms: f64) -> bool {
        self.busy_reason(now_ms).is_some()
    }
}

/// `sceneBusy(now)`: the nine clauses without the frame-level `furnitureRebuilt || tvChanged`.
pub fn scene_busy(inputs: &BusyInputs, now_ms: f64) -> bool {
    inputs.scene_reason(now_ms).is_some()
}

/// The state word of the perf overlay (SCENE-64): `active`, `idle` (idle frames past the grace) or `asleep`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IdleState {
    /// Something animates or moves, or the grace has not run out.
    #[default]
    Active,
    /// Past the grace: the entity sync is skipped, the loop has not slept yet.
    Idle,
    /// The TypeScript loop would not run at all.
    Asleep,
}

impl IdleState {
    /// The word the perf overlay prints.
    pub fn as_str(self) -> &'static str {
        match self {
            IdleState::Active => "active",
            IdleState::Idle => "idle",
            IdleState::Asleep => "asleep",
        }
    }
}

/// Everything that wakes the loop (ui.md 4.5, SHAREDLOGIC-37). Each source is a call to
/// `wake(userInput)` in the TypeScript; [`WakeSource::user_input`] is that flag: real input resets the
/// idle counter of an awake loop, a state change only wakes a sleeper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeSource {
    /// A pointer move over the canvas (not over a side panel).
    CanvasPointerMove,
    /// A pointer press anywhere in the window.
    PointerDown,
    /// A wheel event anywhere in the window.
    Wheel,
    /// A key press anywhere, auto-repeat included.
    KeyDown,
    /// The window was resized.
    Resize,
    /// The window gained focus.
    WindowFocus,
    /// The window became visible again (not minimised, not occluded).
    Visible,
    /// Any authoritative state patch (`room.onStateChange`).
    StatePatch,
    /// Any `m` room message.
    RoomMessage,
    /// A television was added, changed or removed, or its picture finished loading.
    TvChange,
    /// A ref image landed after its first draw (the TypeScript does not wake for the repaint it
    /// schedules; native does, so a slept loop never keeps a stale picture, DEV-MOTION-4).
    RefImage,
    /// The loading phase ended.
    LoadingEnd,
}

impl WakeSource {
    /// Every source, for coverage tests.
    pub const ALL: [WakeSource; 12] = [
        WakeSource::CanvasPointerMove,
        WakeSource::PointerDown,
        WakeSource::Wheel,
        WakeSource::KeyDown,
        WakeSource::Resize,
        WakeSource::WindowFocus,
        WakeSource::Visible,
        WakeSource::StatePatch,
        WakeSource::RoomMessage,
        WakeSource::TvChange,
        WakeSource::RefImage,
        WakeSource::LoadingEnd,
    ];

    /// The `userInput` argument of `wake(userInput)`.
    pub fn user_input(self) -> bool {
        matches!(
            self,
            WakeSource::CanvasPointerMove
                | WakeSource::PointerDown
                | WakeSource::Wheel
                | WakeSource::KeyDown
                | WakeSource::Resize
        )
    }
}

/// What one frame's busy answer lets through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gate {
    /// `!busy && wasBusy`: motion just stopped, the overlays run one final pass.
    pub just_stopped: bool,
    /// The per-frame entity sync (interpolation, clocks, renderer sync) runs. False past the grace.
    pub sync: bool,
    /// This frame put the loop to sleep.
    pub fell_asleep: bool,
}

/// The machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleMachine {
    /// Consecutive frames that were not busy (`idleFrames`).
    pub idle_frames: u32,
    /// Whether the previous frame was busy (`wasBusy`, true at start).
    pub was_busy: bool,
    /// The loop is asleep (`loopAsleep`).
    pub asleep: bool,
}

impl Default for IdleMachine {
    fn default() -> Self {
        Self {
            idle_frames: 0,
            was_busy: true,
            asleep: false,
        }
    }
}

impl IdleMachine {
    /// Feeds one (virtual) frame with whether it was busy (`sceneBusy || furnitureRebuilt || tvChanged`).
    pub fn frame(&mut self, busy: bool) -> Gate {
        if busy {
            self.idle_frames = 0;
        } else {
            self.idle_frames = self.idle_frames.saturating_add(1);
        }
        let just_stopped = !busy && self.was_busy;
        self.was_busy = busy;
        if !busy && self.idle_frames > IDLE_GRACE_FRAMES {
            let mut fell_asleep = false;
            if self.idle_frames >= SLEEP_AFTER_IDLE_FRAMES && !self.asleep {
                self.asleep = true;
                fell_asleep = true;
            }
            return Gate {
                just_stopped,
                sync: false,
                fell_asleep,
            };
        }
        Gate {
            just_stopped,
            sync: true,
            fell_asleep: false,
        }
    }

    /// `wake(userInput)`: if asleep, clear the flag and `idleFrames = 0` and return `true` (the loop
    /// must restart); else a real user input resets `idleFrames` and a patch does not.
    pub fn wake(&mut self, user_input: bool) -> bool {
        if self.asleep {
            self.asleep = false;
            self.idle_frames = 0;
            return true;
        }
        if user_input {
            self.idle_frames = 0;
        }
        false
    }

    /// `wake` for a named source.
    pub fn wake_from(&mut self, source: WakeSource) -> bool {
        self.wake(source.user_input())
    }

    /// `sleepLoop()`: idempotent; returns whether it changed anything. A hidden window calls it at once.
    pub fn sleep(&mut self) -> bool {
        if self.asleep {
            return false;
        }
        self.asleep = true;
        true
    }

    /// The application knows nothing wants a frame until the next wake: skip the empty idle frames the
    /// TypeScript would still run and sleep now.
    pub fn settle(&mut self) {
        self.idle_frames = self.idle_frames.max(SLEEP_AFTER_IDLE_FRAMES);
        self.was_busy = false;
        self.asleep = true;
    }

    /// Whether the next frame would still run the entity sync (interpolation, clocks): awake and not
    /// past the grace. The scheduler asks it before treating a converging pawn as a reason to wake:
    /// past the grace the TypeScript freezes the picture, a pawn at most 0.4 px from its target stays
    /// where it is, and a deadline for it would be a wake that draws nothing new.
    pub fn syncing(&self) -> bool {
        !self.asleep && self.idle_frames <= IDLE_GRACE_FRAMES
    }

    /// The perf overlay's state word.
    pub fn state(&self) -> IdleState {
        if self.asleep {
            IdleState::Asleep
        } else if self.idle_frames > IDLE_GRACE_FRAMES {
            IdleState::Idle
        } else {
            IdleState::Active
        }
    }
}

/// The overlay cadence (SCENE-63): tooltip, name labels and bubbles run when motion just stopped
/// or at least [`OVERLAY_INTERVAL_MS`] after the last pass, on the frame clock.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct OverlayClock {
    /// `lastOverlayAt`, ms (0 at start).
    pub last_ms: f64,
}

impl OverlayClock {
    /// Whether the overlays run on this frame at `now_ms`; records the pass when they do.
    pub fn due(&mut self, now_ms: f64, just_stopped: bool) -> bool {
        if just_stopped || now_ms - self.last_ms >= OVERLAY_INTERVAL_MS {
            self.last_ms = now_ms;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grace_is_six_frames_and_sleep_is_at_120() {
        let mut m = IdleMachine::default();
        assert!(m.frame(true).sync);
        for i in 1..=6 {
            let g = m.frame(false);
            assert!(g.sync, "idle frame {i} is inside the grace");
            assert_eq!(g.just_stopped, i == 1);
        }
        let g = m.frame(false);
        assert!(!g.sync && !g.fell_asleep);
        assert_eq!(m.state(), IdleState::Idle);
        for _ in 8..120 {
            assert!(!m.frame(false).fell_asleep);
        }
        let g = m.frame(false);
        assert!(g.fell_asleep && m.asleep);
        assert_eq!(m.idle_frames, 120);
        assert_eq!(m.state().as_str(), "asleep");
    }

    #[test]
    fn a_patch_wakes_a_sleeper_but_does_not_hold_an_awake_loop_open() {
        let mut m = IdleMachine::default();
        for _ in 0..10 {
            m.frame(false);
        }
        assert!(!m.wake(false));
        assert_eq!(m.idle_frames, 10);
        assert!(!m.wake(true));
        assert_eq!(m.idle_frames, 0);
        m.settle();
        assert!(m.wake(false));
        assert_eq!((m.idle_frames, m.asleep), (0, false));
    }

    #[test]
    fn every_wake_source_wakes_a_sleeper_and_only_input_holds_an_awake_loop_open() {
        for src in WakeSource::ALL {
            let mut m = IdleMachine::default();
            m.settle();
            assert!(m.wake_from(src), "{src:?} must wake a slept loop");
            assert_eq!((m.asleep, m.idle_frames), (false, 0));
            for _ in 0..9 {
                m.frame(false);
            }
            assert!(!m.wake_from(src));
            assert_eq!(
                m.idle_frames,
                if src.user_input() { 0 } else { 9 },
                "{src:?}"
            );
        }
        let inputs: Vec<_> = WakeSource::ALL.iter().filter(|s| s.user_input()).collect();
        assert_eq!(inputs.len(), 5);
    }

    fn pawn_at(dx: f64) -> Pawn {
        let mut p = Pawn::at(100.0, 100.0);
        p.step(0.0);
        p.retarget(100.0 + dx, 100.0);
        p
    }

    #[test]
    fn nothing_set_is_not_busy() {
        let b = BusyInputs::default();
        assert!(!scene_busy(&b, 1e9) && !b.busy(1e9));
        assert_eq!(b.busy_reason(0.0), None);
    }

    #[test]
    fn every_clause_alone_makes_the_scene_busy_and_names_itself() {
        let cases: [(BusyReason, fn(&mut BusyInputs)); 12] = [
            (BusyReason::PortalPicker, |b| b.portal_picker_open = true),
            (BusyReason::AnimatedFurniture, |b| {
                b.animated_furniture = true
            }),
            (BusyReason::AnimatingTv, |b| b.tv_animating = true),
            (BusyReason::Tooltip, |b| b.tooltip_visible = true),
            (BusyReason::LiveBubble, |b| b.note_bubble(1500.0)),
            (BusyReason::CharacterMoving, |b| {
                b.note_character(
                    &pawn_at(5.0),
                    &WarpClock::default(),
                    false,
                    CharacterPose::Idle,
                )
            }),
            (BusyReason::CharacterWarp, |b| {
                let mut w = WarpClock::default();
                w.on_patch(Some(crate::anim::WarpPhase::Spawn), 0.0);
                b.note_character(&pawn_at(0.0), &w, false, CharacterPose::Idle)
            }),
            (BusyReason::CharacterBubbleType, |b| {
                b.note_character(
                    &pawn_at(0.0),
                    &WarpClock::default(),
                    true,
                    CharacterPose::Idle,
                )
            }),
            (BusyReason::CharacterPoseCadence, |b| {
                b.note_character(
                    &pawn_at(0.0),
                    &WarpClock::default(),
                    false,
                    CharacterPose::Typing,
                )
            }),
            (BusyReason::PetMoving, |b| b.note_pet(&pawn_at(5.0))),
            (BusyReason::RacePhase, |b| b.race_phase = 2),
            (BusyReason::KartMoving, |b| {
                let snap = KartSnap::default();
                let mut k = Kart::at(&snap);
                k.heading = 0.5;
                b.note_kart(&k, &snap)
            }),
        ];
        for (reason, set) in cases {
            let mut b = BusyInputs::default();
            set(&mut b);
            assert!(scene_busy(&b, 1000.0), "{reason:?}");
            assert_eq!(b.scene_reason(1000.0), Some(reason));
            b.clear_entities();
            let entity = !matches!(
                reason,
                BusyReason::PortalPicker
                    | BusyReason::AnimatedFurniture
                    | BusyReason::AnimatingTv
                    | BusyReason::Tooltip
                    | BusyReason::LiveBubble
                    | BusyReason::RacePhase
            );
            assert_eq!(
                scene_busy(&b, 1000.0),
                !entity,
                "clear_entities, {reason:?}"
            );
        }
    }

    #[test]
    fn the_frame_level_reasons_join_the_clauses_but_not_scene_busy() {
        let b = BusyInputs {
            furniture_rebuilt: true,
            ..Default::default()
        };
        assert!(!scene_busy(&b, 0.0) && b.busy(0.0));
        assert_eq!(b.busy_reason(0.0), Some(BusyReason::FurnitureRebuilt));
        let b = BusyInputs {
            tv_changed: true,
            ..Default::default()
        };
        assert_eq!(b.busy_reason(0.0), Some(BusyReason::TvChanged));
    }

    #[test]
    fn a_bubble_keeps_the_scene_busy_only_until_it_expires() {
        let mut b = BusyInputs::default();
        b.note_bubble(2000.0);
        b.note_bubble(1000.0); // the latest `until` is what counts
        assert!(scene_busy(&b, 1999.9));
        assert!(!scene_busy(&b, 2000.0), "`until > now` is strict");
        assert!(!scene_busy(&b, 5000.0));
    }

    #[test]
    fn thresholds_are_strict_and_pets_cadence_does_not_count() {
        let mut b = BusyInputs::default();
        b.note_pet(&pawn_at(0.25));
        assert!(!b.busy(0.0), "0.25 px is settled");
        b.note_pet(&pawn_at(0.5));
        assert!(b.busy(0.0));
        // a standing character with no effect, bubble or cadence holds the loop open for nothing
        let mut b = BusyInputs::default();
        b.note_character(
            &pawn_at(0.0),
            &WarpClock::default(),
            false,
            CharacterPose::Idle,
        );
        assert!(!b.busy(0.0));
        let snap = KartSnap::default();
        let mut k = Kart::at(&snap);
        k.heading = 0.02;
        b.note_kart(&k, &snap);
        assert!(!b.busy(0.0), "0.02 rad is settled");
        k.heading = 0.0201;
        b.note_kart(&k, &snap);
        assert!(b.busy(0.0));
    }

    #[test]
    fn overlay_runs_every_50ms_and_once_on_stop() {
        let mut o = OverlayClock::default();
        assert!(o.due(60.0, false));
        assert!(!o.due(100.0, false));
        assert!(o.due(110.0, false));
        assert!(o.due(120.0, true));
        assert!(!o.due(160.0, false));
        assert!(o.due(170.0, false));
    }
}
