//! Karts: art table (`shared/src/office/race/kartArt.ts`), the heading ease
//! (`client/src/render/kartMotion.ts`) and the drive camera
//! (`client/src/render/driveCamera.ts`).

use super::constants::{KART_MAX_SPEED_PX_PER_SEC, TILE};

pub const VEHICLE_W: u32 = 40;
pub const VEHICLE_H: u32 = 32;

/// `VEHICLE_ART` ids, in wire order (`KartSync.art` indexes it).
pub const VEHICLE_ART: [&str; 8] = [
    "car-red",
    "car-blue",
    "car-yellow",
    "car-green",
    "car-orange",
    "car-violet",
    "car-cyan",
    "car-pink",
];

/// `vehicleArt`: unknown index ⇒ the first.
pub fn vehicle_art(index: u8) -> &'static str {
    VEHICLE_ART.get(index as usize).copied().unwrap_or(VEHICLE_ART[0])
}

/// `KART_CATCH_UP_PER_SEC`.
pub const KART_CATCH_UP_PER_SEC: f32 = 30.0;

/// The heading eased the short way round (`kartMotion.ts:51-60`), `k = 1 − exp(−30·min(dt, 0.1))`.
pub fn ease_heading(from: f32, to: f32, dt: f32) -> f32 {
    let k = 1.0 - (-KART_CATCH_UP_PER_SEC * dt.min(0.1)).exp();
    let mut d = to - from;
    while d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    }
    while d <= -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    from + d * k
}

pub const LOOK_AHEAD_TILES: f32 = 3.5;
pub const SPEED_ZOOM_MIN: f32 = 0.75;
pub const SPEED_ZOOM_EASE_PER_SEC: f32 = 2.0;

/// `speedFraction`.
pub fn speed_fraction(speed: f32, max: f32) -> f32 {
    if max > 0.0 { (speed / max).clamp(0.0, 1.0) } else { 0.0 }
}

/// `lookAheadPoint`: the follow target ahead of a moving kart.
pub fn look_ahead(x: f32, y: f32, heading: f32, speed: f32) -> (f32, f32) {
    let f = speed_fraction(speed, KART_MAX_SPEED_PX_PER_SEC) * LOOK_AHEAD_TILES * TILE;
    (x + heading.cos() * f, y + heading.sin() * f)
}

/// `speedZoom`.
pub fn speed_zoom(speed: f32) -> f32 {
    1.0 - (1.0 - SPEED_ZOOM_MIN) * speed_fraction(speed, KART_MAX_SPEED_PX_PER_SEC)
}

/// `easeTowards`.
pub fn ease_towards(from: f32, to: f32, dt: f32, per_sec: f32) -> f32 {
    let k = (dt.max(0.0) * per_sec).min(1.0);
    let n = from + (to - from) * k;
    if (n - to).abs() < 0.002 { to } else { n }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_short_way_and_drive() {
        let h = ease_heading(3.0, -3.0, 1.0);
        assert!(h > 3.0, "wraps through π, got {h}");
        assert_eq!(vehicle_art(200), "car-red");
        assert_eq!(speed_zoom(640.0), 0.75);
        assert_eq!(ease_towards(1.0, 0.75, 10.0, 2.0), 0.75);
        assert_eq!(look_ahead(0.0, 0.0, 0.0, 320.0), (56.0, 0.0));
    }
}
