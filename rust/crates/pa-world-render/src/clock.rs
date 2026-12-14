//! The two client clocks of the Phaser client (RENDER-51): the raw wall clock every PHASE follows
//! (furniture animation, scuffle frame, sip loop, TV, skid fade, and since the pace work the
//! character pose animation, which differs from the Phaser accumulator so that figures in one pose
//! step on the same instants) and Phaser's smoothed delta every ACCUMULATOR follows (warp timer,
//! eases).

use bevy::prelude::*;

use crate::shared::smoother::DeltaSmoother;

#[derive(Resource, Default)]
pub struct FrameClock {
    /// Wall clock in ms since start.
    pub now_ms: f64,
    /// The smoothed frame delta in ms.
    pub delta_ms: f64,
    smoother: DeltaSmoother,
    last_ms: Option<f64>,
    was_focused: bool,
}

impl FrameClock {
    /// The smoothed delta in seconds.
    pub fn dt(&self) -> f32 {
        (self.delta_ms / 1000.0) as f32
    }
}

pub fn tick(time: Res<Time<Real>>, windows: Query<&Window>, mut clock: ResMut<FrameClock>) {
    let now = time.elapsed_secs_f64() * 1000.0;
    let focused = windows.iter().any(|w| w.focused);
    if focused && !clock.was_focused {
        clock.smoother.reset();
    }
    clock.was_focused = focused;
    let raw = clock.last_ms.map(|l| now - l).unwrap_or(0.0);
    clock.last_ms = Some(now);
    clock.now_ms = now;
    clock.delta_ms = clock.smoother.step(raw, focused);
}
