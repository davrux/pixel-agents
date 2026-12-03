//! `race/kartSpec.ts`: every number the handling reads comes from a spec, so a second kind of kart
//! is a row in a table rather than a branch in the model.

use crate::constants::{
    KART_ACCEL_PX_PER_SEC2, KART_BRAKE_PX_PER_SEC2, KART_GRIP_PX_PER_SEC2, KART_MAX_SPEED_PX_PER_SEC,
    KART_TURN_RADIUS_PX,
};

/// `KartSpec`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KartSpec {
    pub id: &'static str,
    pub label: &'static str,
    /// Top speed along the heading, px/s.
    pub max_speed: f64,
    pub accel: f64,
    pub brake: f64,
    /// The most sideways speed the tyres kill per second, px/s². Lower slides sooner.
    pub grip: f64,
    /// The tightest circle it can be steered round, px.
    pub turn_radius: f64,
}

const BALANCED: KartSpec = KartSpec {
    id: "balanced",
    label: "Balanced",
    max_speed: KART_MAX_SPEED_PX_PER_SEC,
    accel: KART_ACCEL_PX_PER_SEC2,
    brake: KART_BRAKE_PX_PER_SEC2,
    grip: KART_GRIP_PX_PER_SEC2,
    turn_radius: KART_TURN_RADIUS_PX,
};

/// `KART_SPECS`.
pub const KART_SPECS: [KartSpec; 3] = [
    BALANCED,
    // Faster in a straight line and it will not stay with the balanced kart through a corner.
    KartSpec {
        id: "sprinter",
        label: "Sprinter",
        max_speed: 249.0,
        accel: 325.0,
        grip: 520.0,
        turn_radius: 98.0,
        ..BALANCED
    },
    // Slower down the straight, holds a tighter line.
    KartSpec {
        id: "gripper",
        label: "Gripper",
        max_speed: 184.0,
        accel: 260.0,
        grip: 700.0,
        turn_radius: 68.0,
        ..BALANCED
    },
];

/// `DEFAULT_KART_SPEC`.
pub const DEFAULT_KART_SPEC: KartSpec = BALANCED;

/// `kartSpec`: the spec for an id — the default for anything this build does not recognise.
pub fn kart_spec(id: &str) -> &'static KartSpec {
    KART_SPECS.iter().find(|s| s.id == id).unwrap_or(&KART_SPECS[0])
}
