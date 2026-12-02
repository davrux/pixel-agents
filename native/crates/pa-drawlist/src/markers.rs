//! Head markers (RENDER-33), the pet badge (RENDER-38) and the coffee sip loop.
//!
//! `client/src/render/markerIcons.ts` and `PhaserRenderer.ts:130-174, 951-1000`. A marker is a
//! glyph rasterised at `res` times its world size (`res` bucketed from the zoom so a slow wheel
//! zoom reuses pictures), drawn at its raster size over `res`, LINEAR filtered. The raster itself
//! is pa-text's [`pa_text::rasterize_marker`]; this module owns the geometry and the clocks.

use pa_text::MARKER_COLOR;

/// Cap on the raster scale: the camera itself never zooms past 14 (`MAX_RES`).
pub const MAX_RES: u32 = 16;
/// Coffee sip loop length in ms (`SIP_PERIOD_MS`).
pub const SIP_PERIOD_MS: f64 = 2200.0;
/// Marker em-box heights in world px.
pub const SIZE_DRINK: f64 = 7.5;
/// The `💤 afk` label's size.
pub const SIZE_AFK: f64 = 6.0;
/// A pet badge's size.
pub const SIZE_PET_BADGE: f64 = 6.5;
/// Row offset above the head, scaled by `frameH / 32` (`MARKER_ROW_OFFSET_PX`).
pub const ROW_OFFSET_PX: f64 = 34.0;
/// Gap between two markers (`MARKER_GAP_PX`).
pub const GAP_PX: f64 = 1.5;
/// Bottom of a pet's badge above its feet (`PET_BADGE_OFFSET_PX`).
pub const PET_BADGE_OFFSET_PX: f64 = 18.0;
/// The `afk` label colour (`MARKER_AFK_COLOR`).
pub const AFK_COLOR: [u8; 4] = [0xff, 0xd9, 0x8a, 0xff];

/// `markerResolution(zoom)`: `clamp(ceil(zoom), 1, 16)`.
pub fn marker_resolution(zoom: f64) -> u32 {
    let c = zoom.ceil();
    if c.is_nan() {
        // `Math.max(1, Math.min(16, NaN))` is NaN; nothing draws at a NaN zoom, and 1 is the
        // resolution of the default view.
        return 1;
    }
    c.clamp(1.0, f64::from(MAX_RES)) as u32
}

/// `sipOffset(nowMs)`: tilt back, then straighten while lifted, on a 2.2 s loop. `lift` is in em
/// (the caller multiplies it by the marker's world size).
pub fn sip_offset(now_ms: f64) -> (f64, f64) {
    let p = (now_ms % SIP_PERIOD_MS) / SIP_PERIOD_MS;
    let ease = |t: f64| t * t * (3.0 - 2.0 * t); // ~ CSS ease-in-out
    const TILT: f64 = -0.28; // rad, about -16 degrees
    const LIFT: f64 = 0.066; // em per keyframe step
    if p < 0.3 {
        let t = ease(p / 0.3);
        return (TILT * t, LIFT * t);
    }
    if p < 0.55 {
        let t = ease((p - 0.3) / 0.25);
        return (TILT * (1.0 - t), LIFT * (1.0 + t));
    }
    let t = ease((p - 0.55) / 0.45);
    (0.0, LIFT * 2.0 * (1.0 - t))
}

/// One marker over a head.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkerSpec {
    /// The glyph or label.
    pub text: &'static str,
    /// Em-box height in world px.
    pub size: f64,
    /// Fill colour (colour glyphs ignore it).
    pub color: [u8; 4],
    /// Tilt-and-lift loop.
    pub sip: bool,
}

/// The coffee cup.
pub const COFFEE: MarkerSpec = MarkerSpec {
    text: "\u{2615}",
    size: SIZE_DRINK,
    color: MARKER_COLOR,
    sip: true,
};
/// The drink glyph.
pub const DRINK: MarkerSpec = MarkerSpec {
    text: "\u{1F4A7}",
    size: SIZE_DRINK,
    color: MARKER_COLOR,
    sip: true,
};
/// `💤 afk`.
pub const AFK: MarkerSpec = MarkerSpec {
    text: "\u{1F4A4} afk",
    size: SIZE_AFK,
    color: AFK_COLOR,
    sip: false,
};
/// A pet that won the scuffle.
pub const BADGE_WIN: MarkerSpec = MarkerSpec {
    text: "\u{1F3C6}",
    size: SIZE_PET_BADGE,
    color: MARKER_COLOR,
    sip: false,
};
/// A pet that lost.
pub const BADGE_LOSE: MarkerSpec = MarkerSpec {
    text: "\u{1F4AB}",
    size: SIZE_PET_BADGE,
    color: MARKER_COLOR,
    sip: false,
};

/// The markers a character shows, in row order: `☕` for the coffee pose, `💧` for the drink
/// pose, `💤 afk` when away. None while a warp runs (the caller's rule).
pub fn markers_for(pose: &str, afk: bool) -> Vec<MarkerSpec> {
    let mut v = Vec::new();
    if pose == "coffee" {
        v.push(COFFEE);
    }
    if pose == "drink" {
        v.push(DRINK);
    }
    if afk {
        v.push(AFK);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolution_is_the_ceiling_of_the_zoom_clamped() {
        assert_eq!(marker_resolution(0.2), 1);
        assert_eq!(marker_resolution(1.0), 1);
        assert_eq!(marker_resolution(1.5), 2);
        assert_eq!(marker_resolution(5.2), 6);
        assert_eq!(marker_resolution(14.0), 14);
        assert_eq!(marker_resolution(20.0), 16);
    }

    #[test]
    fn the_sip_loop_is_continuous_at_its_keyframes() {
        let at = |p: f64| sip_offset(p * SIP_PERIOD_MS);
        let (r0, l0) = at(0.0);
        assert_eq!((r0, l0), (0.0, 0.0));
        let (ra, la) = at(0.2999999);
        let (rb, lb) = at(0.3);
        assert!((ra - rb).abs() < 1e-6 && (la - lb).abs() < 1e-6);
        let (rc, lc) = at(0.5499999);
        let (rd, ld) = at(0.55);
        assert!((rc - rd).abs() < 1e-6 && (lc - ld).abs() < 1e-6);
        assert!((sip_offset(0.3 * SIP_PERIOD_MS).0 + 0.28).abs() < 1e-12);
    }

    #[test]
    fn markers_follow_the_pose_and_afk() {
        assert!(markers_for("walk", false).is_empty());
        assert_eq!(markers_for("coffee", true).len(), 2);
        assert_eq!(markers_for("drink", false)[0].text, "\u{1F4A7}");
    }
}
