//! Time and camera as pure functions and small state machines (wave 2): Phaser's camera (zoom about
//! the centre, clamp, bounds, follow, drive look-ahead and speed zoom, wheel steps), the client
//! clocks and the virtual 60 Hz game clock, per-character animation clocks, interpolation, the
//! frame update order, the idle machine, and the [`sched::FrameScheduler`] that decides when the
//! next frame is needed.
//!
//! No GPU, no I/O, no threads, no system library. Everything is plain `f64` and `u32` so that it is
//! proven against fixtures recorded from the TypeScript (`native/oracle/pa-motion/gen.sh` writes
//! `tests/fixtures/`, `native/fixtures/sharedlogic/client_pure.json` carries the drive-camera
//! functions) and against Phaser 4.2.1's own `BaseCamera`, `Camera` and `TimeStep`, which the
//! generator loads and drives.
//!
//! | module | what | feature IDs |
//! |---|---|---|
//! | [`camera`] | camera, clamp, bounds, follow, drive camera, wheel | RENDER-02..06, RENDER-50, SCENE-18, 26, 41..43 |
//! | [`clock`] | delta smoother, `TimeStep`, virtual game clock | RENDER-51 |
//! | [`anim`] | character frame clock, matrix-effect timer | RENDER-29, SCENE-30 |
//! | [`interp`] | pawn and kart interpolation, carry, visible change | RENDER-30, SCENE-31, 38, 61 |
//! | [`idle`] | busy / idle / sleep machine, overlay cadence | RENDER-46, SCENE-62, 63, SHAREDLOGIC-37, UI-74 |
//! | [`frame`] | frame update order and the loop that runs it | SCENE-60 |
//! | [`sched`] | next deadline or `None`; boundaries of frames of unequal length | RENDER-46, UI-74 |
//!
//! A horizontal-only wheel event does not zoom (DEV-24).

pub mod anim;
pub mod camera;
pub mod clock;
pub mod frame;
pub mod idle;
pub mod interp;
pub mod sched;

pub use camera::{Bounds, Camera, DriveInput, Follow, FrameInput};

use std::time::Instant;

/// Time source for tests and the app.
pub fn now() -> Instant {
    Instant::now()
}
