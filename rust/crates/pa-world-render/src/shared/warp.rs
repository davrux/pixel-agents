//! The warp curves of `client/src/render/warpFx.ts` plus `warpProgress`
//! (`shared/src/office/engine/matrixEffect.ts`), the sip loop and the pet pose map — the pure
//! presentation maths, so they can be golden-tested against the TypeScript.

use super::effects::{BEAM_BAND_PX, MATRIX_RAIN_BAND_PX, WarpStyleId, warp_style_str};

/// What a character's warp needs to know: the raw synced style string (`''` = none), the phase
/// (`spawn`/`despawn`) and the CLIENT-advanced timer.
#[derive(Clone, Copy, Debug)]
pub struct WarpState<'a> {
    pub style: &'a str,
    pub effect: &'a str,
    pub timer: f64,
    pub id: i32,
}

/// `warpProgress`.
pub fn warp_progress(w: &WarpState) -> f64 {
    (w.timer / warp_style_str(w.style).duration_sec).clamp(0.0, 1.0)
}

/// `warpBodyAlpha`: tests the RAW style string, as the TypeScript does.
pub fn warp_body_alpha(w: &WarpState) -> f64 {
    if w.style == "implode" || w.style == "fold" {
        return 1.0;
    }
    let p = warp_progress(w);
    if w.effect == "spawn" {
        (p * 1.35).min(1.0)
    } else {
        (1.0 - p * 1.15).max(0.0)
    }
}

/// `WarpBodyTransform`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyTransform {
    pub scale_x: f64,
    pub scale_y: f64,
    /// Degrees, positive = clockwise.
    pub angle: f64,
    pub darken: f64,
}

pub const NO_TRANSFORM: BodyTransform = BodyTransform {
    scale_x: 1.0,
    scale_y: 1.0,
    angle: 0.0,
    darken: 0.0,
};

/// `warpBodyTransform`: implode and fold only.
pub fn warp_body_transform(w: &WarpState) -> Option<BodyTransform> {
    if w.style != "implode" && w.style != "fold" {
        return None;
    }
    let p = warp_progress(w);
    let pull = if w.effect == "spawn" { 1.0 - p } else { p };
    if w.style == "fold" {
        return Some(BodyTransform {
            scale_x: 1.0 + pull * 0.18,
            scale_y: (1.0 - pull.powf(0.85)).max(0.01),
            angle: 0.0,
            darken: 0.0,
        });
    }
    Some(BodyTransform {
        scale_x: (1.0 - pull.powf(1.2)).max(0.01),
        scale_y: (1.0 - pull.powf(2.8)).max(0.01),
        angle: pull.powi(2) * 90.0,
        darken: pull.powf(1.4).min(1.0),
    })
}

/// `warpOverlayAlpha`: the matrix flicker, a hash of the character id and a 30 fps step.
pub fn warp_overlay_alpha(w: &WarpState) -> f64 {
    if w.style != "matrix" {
        return 1.0;
    }
    let t = (w.timer * 30.0).floor() as i64;
    let hash = (w.id as i64 * 7 + t * 31) & 0xff;
    if hash < 205 { 1.0 } else { 0.72 }
}

/// How a style's art is laid over the figure (`warpOverlay`, minus the texture lookup).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OverlayKind {
    /// A tiling sweep (matrix, beam): the band height in px.
    Tile { band_px: f64 },
    /// A frame sequence anchored at the feet (scaled by height) or the centre (authored size).
    Frames { centre: bool },
}

/// `TILE_BANDS` / `FRAME_ANCHORS`.
pub fn overlay_kind(id: WarpStyleId) -> OverlayKind {
    match id {
        WarpStyleId::Matrix => OverlayKind::Tile {
            band_px: MATRIX_RAIN_BAND_PX,
        },
        WarpStyleId::Beam => OverlayKind::Tile { band_px: BEAM_BAND_PX },
        WarpStyleId::Implode | WarpStyleId::Fold => OverlayKind::Frames { centre: true },
        WarpStyleId::Phoenix | WarpStyleId::Smoke => OverlayKind::Frames { centre: false },
    }
}

/// `warpBandScrollY`.
pub fn warp_band_scroll_y(progress: f64, frame_h: f64, band_px: f64) -> f64 {
    band_px - progress * (frame_h + band_px)
}

/// `warpBandScrollX`.
pub fn warp_band_scroll_x(id: i32, frame_w: u32) -> u32 {
    ((id as i64 * 11).unsigned_abs() % frame_w.max(1) as u64) as u32
}

/// `sipOffset` (`PhaserRenderer.ts:157-174`): (rotation in rad, lift in em).
pub fn sip_offset(now_ms: f64) -> (f64, f64) {
    let p = now_ms.rem_euclid(super::constants::SIP_PERIOD_MS) / super::constants::SIP_PERIOD_MS;
    let ease = |t: f64| t * t * (3.0 - 2.0 * t);
    const TILT: f64 = -0.28;
    const LIFT: f64 = 0.066;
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

/// `petPose` (`shared/src/office/engine/pets.ts:728`).
pub fn pet_pose(state: &str) -> &'static str {
    match state {
        "wander" => "walk",
        "sit" | "lose" => "sit",
        "drink" => "drink",
        "feed" => "feed",
        "talk" | "win" => "talk",
        _ => "idle",
    }
}

/// The pet kind index as a sheet-id prefix: 1 cat, 2 bird, anything else dog.
pub fn pet_kind_name(kind: u8) -> &'static str {
    match kind {
        1 => "cat",
        2 => "bird",
        _ => "dog",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w<'a>(style: &'a str, effect: &'a str, timer: f64) -> WarpState<'a> {
        WarpState {
            style,
            effect,
            timer,
            id: 3,
        }
    }

    #[test]
    fn alpha_and_transform() {
        assert_eq!(warp_body_alpha(&w("matrix", "spawn", 0.35)), 0.675);
        assert_eq!(warp_body_alpha(&w("", "despawn", 0.7)), 0.0);
        assert_eq!(warp_body_alpha(&w("fold", "despawn", 0.2)), 1.0);
        assert!(warp_body_transform(&w("beam", "spawn", 0.1)).is_none());
        let t = warp_body_transform(&w("implode", "despawn", 0.65)).unwrap();
        assert_eq!((t.scale_x, t.scale_y, t.angle, t.darken), (0.01, 0.01, 90.0, 1.0));
        let f = warp_body_transform(&w("fold", "spawn", 0.0)).unwrap();
        assert_eq!(f.scale_y, 0.01);
        assert!((f.scale_x - 1.18).abs() < 1e-12);
    }

    #[test]
    fn sip_and_bands() {
        assert_eq!(sip_offset(0.0), (0.0, 0.0));
        let (r, l) = sip_offset(660.0);
        assert!((r + 0.28).abs() < 1e-12 && (l - 0.066).abs() < 1e-12);
        assert_eq!(warp_band_scroll_x(-5, 32), 23);
        assert_eq!(warp_band_scroll_y(0.0, 32.0, 28.0), 28.0);
        assert_eq!(pet_pose("win"), "talk");
        assert_eq!(pet_pose("despawn"), "idle");
    }
}
