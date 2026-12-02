//! The frame update order (SCENE-60, RENDER-46 step list) and the loop that runs it on the virtual
//! game clock.
//!
//! One TypeScript frame is `OfficeScene.update(time, delta)` followed by Phaser's render. Here a
//! frame is a virtual step of the [`crate::clock::GameClock`]; the application implements
//! [`Hooks`] for the two halves the idle gate separates, and [`Loop::run`] performs the order:
//!
//! 1. [`Hooks::pre`] — steps 1 to 10 of [`UpdateStep`], which run on EVERY frame including idle
//!    ones: kart interpolation, the camera ([`crate::Camera::update`]), portal auto-close,
//!    furniture rebuild, televisions, prompts, race overlay, and finally the busy answer;
//! 2. the idle gate ([`crate::idle::IdleMachine::frame`]);
//! 3. [`Hooks::sync`] — step 12, only past the gate: character and pet interpolation, matrix timers,
//!    animation clocks, renderer sync and, on the 20 Hz cadence, the overlays.
//!
//! The loop never runs a frame while asleep: the clock freezes the moment the machine sleeps, and a
//! wake re-anchors it with one immediate step (`loop.wake()` ticks at once).

use crate::clock::{GameClock, VirtualStep};
use crate::idle::{IdleMachine, OverlayClock};

/// The steps of a frame, in the order they run (scene.md 4.1; the numbers are the spec's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateStep {
    /// 1. Kart interpolation (always, even idle; BEFORE the camera, which is observable as judder).
    InterpolateKarts,
    /// 2. Re-apply the camera bounds when the driving flag flipped.
    DrivingBounds,
    /// 3. Drive camera: measure speed, ease the drive zoom, `applyZoom`.
    DriveCamera,
    /// 4. Follow camera.
    FollowCamera,
    /// 5. Portal picker auto-close.
    PortalPicker,
    /// 6. Furniture rebuild if dirty and a catalog exists.
    FurnitureRebuild,
    /// 7. Television targets if the furniture was rebuilt or the TVs are dirty.
    Televisions,
    /// 8. Kart prompt.
    KartPrompt,
    /// 9. Race overlay.
    RaceOverlay,
    /// 10. The busy answer and the idle counter.
    BusyAndIdle,
    /// 11. The idle return (past the grace; sleep at 120).
    IdleReturn,
    /// 12. Character interpolation, matrix timers, animation clocks, pets, renderer sync, TV layer,
    ///     overlays at 20 Hz. Only when the gate lets the frame through.
    Sync,
}

/// The order of one frame.
pub const UPDATE_ORDER: [UpdateStep; 12] = [
    UpdateStep::InterpolateKarts,
    UpdateStep::DrivingBounds,
    UpdateStep::DriveCamera,
    UpdateStep::FollowCamera,
    UpdateStep::PortalPicker,
    UpdateStep::FurnitureRebuild,
    UpdateStep::Televisions,
    UpdateStep::KartPrompt,
    UpdateStep::RaceOverlay,
    UpdateStep::BusyAndIdle,
    UpdateStep::IdleReturn,
    UpdateStep::Sync,
];

impl UpdateStep {
    /// Whether this step runs on an idle frame (only [`UpdateStep::Sync`] is skipped).
    pub fn runs_when_idle(self) -> bool {
        !matches!(self, UpdateStep::Sync)
    }
}

/// What the application does per frame.
pub trait Hooks {
    /// Steps 1-10: runs on every frame. Returns `busy` (`sceneBusy || furnitureRebuilt || tvChanged`).
    fn pre(&mut self, step: &VirtualStep) -> bool;
    /// Step 12: the entity work, called only when the idle gate lets the frame through.
    /// `overlay_due` is the 20 Hz overlay cadence (always true on the frame motion stopped).
    fn sync(&mut self, step: &VirtualStep, overlay_due: bool);
}

/// What one [`Loop::run`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RunReport {
    /// Virtual frames run.
    pub steps: u32,
    /// Of those, frames that went through the idle gate to [`Hooks::sync`].
    pub synced: u32,
    /// The loop fell asleep during this run.
    pub fell_asleep: bool,
}

/// The clock, the idle machine and the overlay cadence together.
#[derive(Debug, Clone, Default)]
pub struct Loop {
    /// The virtual game clock.
    pub clock: GameClock,
    /// The busy / idle / sleep machine.
    pub idle: IdleMachine,
    /// The 20 Hz overlay cadence.
    pub overlay: OverlayClock,
}

impl Loop {
    /// Whether the TypeScript loop would be running.
    pub fn awake(&self) -> bool {
        !self.idle.asleep
    }

    /// Runs every virtual frame due at `wall_ms` through the update order.
    pub fn run(&mut self, wall_ms: f64, hooks: &mut impl Hooks) -> RunReport {
        let mut report = RunReport::default();
        let n = self.clock.begin(wall_ms, self.awake());
        for _ in 0..n {
            let Some(step) = self.clock.step() else { break };
            report.steps += 1;
            let busy = hooks.pre(&step);
            let gate = self.idle.frame(busy);
            if gate.sync {
                let due = self.overlay.due(step.wall_ms, gate.just_stopped);
                hooks.sync(&step, due);
                report.synced += 1;
            }
            if gate.fell_asleep {
                report.fell_asleep = true;
                self.clock.freeze();
                break;
            }
        }
        report
    }

    /// `wake(userInput)`: any input, patch, focus, resize, late ref image, TV change. A patch passes
    /// `false` (wakes a sleeper, does not hold an awake loop open), real input `true`.
    pub fn wake(&mut self, user_input: bool) {
        self.idle.wake(user_input);
    }

    /// `wake` for a named source (see [`crate::idle::WakeSource`]).
    pub fn wake_from(&mut self, source: crate::idle::WakeSource) {
        self.idle.wake_from(source);
    }

    /// The window was hidden (`visibilitychange` hidden): sleep at once, no grace.
    pub fn hide(&mut self) {
        self.idle.sleep();
        self.clock.freeze();
    }

    /// The window is visible again: `wake()`.
    pub fn show(&mut self) {
        self.idle.wake(false);
    }

    /// Nothing wants a frame until the next wake: skip the empty idle frames and sleep now.
    pub fn settle(&mut self) {
        self.idle.settle();
        self.clock.freeze();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::STEP_MS;

    struct Script {
        busy: Vec<bool>,
        pre: usize,
        synced: usize,
    }
    impl Hooks for Script {
        fn pre(&mut self, _: &VirtualStep) -> bool {
            let b = self.busy.get(self.pre).copied().unwrap_or(false);
            self.pre += 1;
            b
        }
        fn sync(&mut self, _: &VirtualStep, _: bool) {
            self.synced += 1;
        }
    }

    #[test]
    fn a_still_world_runs_126_frames_then_sleeps_and_freezes() {
        let mut l = Loop::default();
        let mut s = Script {
            busy: vec![true],
            pre: 0,
            synced: 0,
        };
        // draws 900 ms apart (54 frames each) until the 120th idle frame puts the loop to sleep
        l.run(0.0, &mut s);
        let mut fell = false;
        for i in 1..10 {
            fell |= l.run(f64::from(i) * 900.0, &mut s).fell_asleep;
        }
        assert!(fell);
        assert_eq!(l.idle.idle_frames, 120);
        assert_eq!(s.synced, 1 + 6);
        let frozen = l.clock.now_ms;
        let r = l.run(20_000.0, &mut s);
        assert_eq!(r.steps, 0);
        assert_eq!(l.clock.now_ms, frozen);
        l.wake(false);
        assert_eq!(l.run(21_000.0, &mut s).steps, 1);
        assert!(l.clock.due_wall_ms(1).unwrap() > 21_000.0 + STEP_MS * 0.5);
    }

    #[test]
    fn hidden_sleeps_immediately() {
        let mut l = Loop::default();
        let mut s = Script {
            busy: vec![true; 100],
            pre: 0,
            synced: 0,
        };
        l.run(0.0, &mut s);
        l.hide();
        assert_eq!(l.run(100.0, &mut s).steps, 0);
        l.show();
        assert_eq!(l.run(5_000.0, &mut s).steps, 1);
    }

    #[test]
    fn only_the_sync_step_is_skipped_when_idle() {
        let idle: Vec<_> = UPDATE_ORDER
            .iter()
            .filter(|s| !s.runs_when_idle())
            .collect();
        assert_eq!(idle, [&UpdateStep::Sync]);
    }
}
