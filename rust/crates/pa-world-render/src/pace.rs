//! How often the client draws — as often as what is on screen changes, and no more (RENDER-46).
//!
//! The Phaser client redraws at display rate whenever anything animates (a seated typing agent
//! keeps the loop awake); the native budget asks for a redraw only when a frame boundary changes
//! the picture (render.md §7). So three tiers:
//!
//! - **motion** — something moves every frame: a character's or kart's interpolated position
//!   changed ON SCREEN, a warp effect runs, a kart's heading is still easing, or the viewer just
//!   gave input: continuous.
//! - **slow** — the only thing moving on screen is a pet: 30 fps (a pet walks 2.5 tiles a second;
//!   the Phaser client's `slow` tier, 93265ea0).
//! - **boundary** — something animates in steps (a walk/typing/coffee cadence, furniture, a TV
//!   GIF, a scuffle cloud, the sip loop, fading skid marks): wake at the soonest boundary any
//!   drawing system asked for ([`PaceRequest`]), at least 10 ms and at most 100 ms away.
//! - **idle** — wake ten times a second, which keeps the socket serviced and notices a pawn
//!   starting to move within 100 ms; every replicated update also lands within that.
//!
//! Motion nobody can see costs no frames: a pawn counts only while it is inside the viewport (plus
//! a margin, so one walking in is picked up before it shows), as in the Phaser client.
//!
//! winit wakes the loop on any window event (cursor, keys, resize) in every tier, so input is
//! never late. A sheet or picture that finishes loading is picked up on the next idle wake.

use std::collections::HashMap;
use std::time::Duration;

use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::winit::{UpdateMode, WinitSettings};
use pa_proto::{PawnPos, Pet};

use crate::camera::WorldCamera;

use crate::draw::PaceRequest;

/// Input this recent keeps the loop continuous (a click becomes a walk a moment later).
const INPUT_HOT: f64 = 0.75;
const IDLE_WAIT_MS: f64 = 100.0;
const MIN_WAIT_MS: f64 = 10.0;
/// The `slow` tier: only pets move.
const PET_WAIT_MS: f64 = 1000.0 / 30.0;
/// How far outside the viewport a mover still counts, in screen pixels (a 64 px figure at zoom).
const VIEW_MARGIN_PX: f32 = 96.0;

pub struct PacePlugin;

/// What the pacer chose for the next frame — read by the F8 performance overlay.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct PaceInfo {
    pub motion: Motion,
    /// The wait before the next frame when not continuous, in ms (0 while continuous).
    pub wait_ms: f32,
}

impl PaceInfo {
    /// The tier's name, as the Phaser overlay names its states.
    pub fn label(&self) -> &'static str {
        match self.motion {
            Motion::Full => "motion",
            Motion::Pets => "slow",
            Motion::None if self.wait_ms < IDLE_WAIT_MS as f32 - 0.5 => "ambient",
            Motion::None => "idle",
        }
    }
}

impl Plugin for PacePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(WinitSettings::game())
            .init_resource::<PaceInfo>()
            .add_systems(First, reset)
            .add_systems(Last, pace);
    }
}

fn reset(mut req: ResMut<PaceRequest>) {
    *req = PaceRequest::default();
}

/// What moved on screen this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    #[default]
    None,
    /// Only pets.
    Pets,
    /// A character, a kart, an effect, or fresh input.
    Full,
}

/// The update mode for this frame's requests.
pub fn mode_for(motion: Motion, next_ms: Option<f64>) -> UpdateMode {
    match motion {
        Motion::Full => UpdateMode::Continuous,
        Motion::Pets => {
            let ms = next_ms.map_or(PET_WAIT_MS, |n| n.min(PET_WAIT_MS)).max(MIN_WAIT_MS);
            UpdateMode::reactive_low_power(Duration::from_micros((ms * 1000.0) as u64))
        }
        Motion::None => {
            let ms = next_ms.unwrap_or(IDLE_WAIT_MS).clamp(MIN_WAIT_MS, IDLE_WAIT_MS);
            UpdateMode::reactive_low_power(Duration::from_micros((ms * 1000.0) as u64))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn pace(
    time: Res<Time<Real>>,
    mut last_input: Local<f64>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut wheel: MessageReader<MouseWheel>,
    pawns: Query<(Entity, &PawnPos, Has<Pet>)>,
    cam: Res<WorldCamera>,
    mut last_pos: Local<HashMap<Entity, Vec2>>,
    req: Res<PaceRequest>,
    mut settings: ResMut<WinitSettings>,
    mut info: ResMut<PaceInfo>,
) {
    let now = time.elapsed_secs_f64();
    if buttons.get_pressed().next().is_some() || keys.get_pressed().next().is_some() || wheel.read().next().is_some() {
        *last_input = now;
    }
    // By VALUE, not by change detection: interpolation writes the component every frame whether
    // or not it moved.
    let on_screen = |p: Vec2| {
        let s = cam.world_to_screen(p);
        s.x > -VIEW_MARGIN_PX
            && s.y > -VIEW_MARGIN_PX
            && s.x < cam.view.x + VIEW_MARGIN_PX
            && s.y < cam.view.y + VIEW_MARGIN_PX
    };
    let (mut full, mut pets) = (false, false);
    for (e, pos, is_pet) in &pawns {
        let Some(prev) = last_pos.insert(e, pos.0) else {
            continue;
        };
        // Seen if either end of this frame's step is in view: one walking in counts at once.
        if prev.distance_squared(pos.0) > 1e-6 && (on_screen(pos.0) || on_screen(prev)) {
            if is_pet {
                pets = true;
            } else {
                full = true;
            }
        }
    }
    last_pos.retain(|e, _| pawns.contains(*e));
    let motion = if full || req.motion || now - *last_input < INPUT_HOT {
        Motion::Full
    } else if pets {
        Motion::Pets
    } else {
        Motion::None
    };
    let mode = mode_for(motion, req.next_ms);
    let wait_ms = match mode {
        UpdateMode::Reactive { wait, .. } => wait.as_secs_f32() * 1000.0,
        _ => 0.0,
    };
    // Read before writing: a `ResMut` deref alone marks the resource changed.
    if info.motion != motion || (info.wait_ms - wait_ms).abs() > 0.01 {
        *info = PaceInfo { motion, wait_ms };
    }
    if settings.focused_mode != mode {
        settings.focused_mode = mode;
    }
    // Out of focus nobody is clicking; motion still draws, but at most at 30 fps.
    let unfocused = match mode {
        UpdateMode::Continuous => UpdateMode::reactive_low_power(Duration::from_millis(33)),
        m => m,
    };
    if settings.unfocused_mode != unfocused {
        settings.unfocused_mode = unfocused;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers() {
        let ms = |m: u64| UpdateMode::reactive_low_power(Duration::from_millis(m));
        assert_eq!(mode_for(Motion::Full, Some(5.0)), UpdateMode::Continuous);
        assert_eq!(mode_for(Motion::None, Some(300.0)), ms(100));
        assert_eq!(mode_for(Motion::None, Some(75.0)), ms(75));
        assert_eq!(mode_for(Motion::None, Some(1.0)), ms(10));
        assert_eq!(mode_for(Motion::None, None), ms(100));
        // Pets alone: 30 fps, or sooner when a boundary asks for it.
        assert_eq!(
            mode_for(Motion::Pets, None),
            UpdateMode::reactive_low_power(Duration::from_micros(33_333))
        );
        assert_eq!(
            mode_for(Motion::Pets, Some(500.0)),
            UpdateMode::reactive_low_power(Duration::from_micros(33_333))
        );
        assert_eq!(mode_for(Motion::Pets, Some(20.0)), ms(20));
    }
}
