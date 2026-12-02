//! Phaser's camera as the client uses it (RENDER-02..06, RENDER-50, SCENE-18, SCENE-26, SCENE-41..43).
//!
//! Everything here is plain numbers. The camera zooms about the viewport centre, its scroll is
//! clamped with Phaser's own formula (`BaseCamera.clampX`), follow re-centres on the INTERPOLATED
//! position of the local player (or, driving, on a look-ahead point), a drag detaches it and
//! movement re-attaches it, and the driving widening is an eased factor on the zoom the wheel
//! chose. Sources: `OfficeScene.ts` 2054-2158, 2563-2607, 4238-4310; `render/driveCamera.ts`;
//! Phaser 4.2.1 `BaseCamera.js` / `Camera.js`.
//!
//! The camera is pure: the scene hands it the frame's inputs ([`FrameInput`]) and the renderer reads
//! [`Camera::view`] after [`Camera::pre_render`], which is where Phaser clamps the scroll again.
//!
//! One deviation from the TypeScript is recorded as DEV-24: a wheel event whose `deltaY` is exactly
//! zero (a horizontal-only scroll) does not zoom.

use pa_shared::consts::{KART_MAX_SPEED_PX_PER_SEC, TILE_SIZE};
use pa_shared::js;

/// Default zoom on the first layout (`DEFAULT_ZOOM`, `OfficeScene.ts:220`).
pub const DEFAULT_ZOOM: f64 = 1.5;
/// Zoom ceiling (`OfficeScene.ts:2098,2147`).
pub const MAX_ZOOM: f64 = 14.0;
/// The hard floor under `min_zoom` so a pathological map cannot zoom out to nothing.
pub const MIN_ZOOM_FLOOR: f64 = 0.2;
/// A zoom write below this difference is ignored (`applyZoom`, `OfficeScene.ts:2099`).
pub const ZOOM_WRITE_EPSILON: f64 = 1e-4;
/// Wheel factor per event for a positive `deltaY` (zoom out).
pub const WHEEL_OUT_FACTOR: f64 = 0.9;
/// Wheel factor per event otherwise (zoom in).
pub const WHEEL_IN_FACTOR: f64 = 1.1;
/// How far ahead of itself the camera looks at full speed, in tiles (`LOOK_AHEAD_TILES`).
pub const LOOK_AHEAD_TILES: f64 = 3.5;
/// The zoom factor at full speed (`SPEED_ZOOM_MIN`).
pub const SPEED_ZOOM_MIN: f64 = 0.75;
/// How fast the widening follows a change of speed, per second (`SPEED_ZOOM_EASE_PER_SEC`).
pub const SPEED_ZOOM_EASE_PER_SEC: f64 = 2.0;
/// Default snap distance of [`ease_towards`].
pub const EASE_EPSILON: f64 = 0.002;
/// A detached follow camera re-attaches once the target moved more than this on either axis.
pub const FOLLOW_REATTACH_PX: f64 = 0.5;
/// Top speed the drive camera normalises against (`KART_MAX_SPEED_PX_PER_SEC`).
pub const DRIVE_MAX_SPEED: f64 = KART_MAX_SPEED_PX_PER_SEC as f64;
/// Clear colour of the camera, `#171514` (RENDER-01, SCENE-18).
pub const CLEAR_COLOR: [u8; 3] = [0x17, 0x15, 0x14];

/// Camera bounds rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    /// Left.
    pub x: f64,
    /// Top.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// Follow target: who the camera is centred on right now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Follow {
    /// Pawn being followed (the local player's id).
    pub target: i64,
    /// Driving: look-ahead and speed zoom apply, the target is the look-ahead point.
    pub driving: bool,
}

/// The driven kart as the camera needs it: its INTERPOLATED position and heading and the synced
/// velocity (px/s). Kart interpolation must have run before the camera in the same frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DriveInput {
    /// Interpolated x.
    pub x: f64,
    /// Interpolated y.
    pub y: f64,
    /// `drawHeading ?? heading`, radians.
    pub draw_heading: f64,
    /// Synced velocity x, px/s.
    pub vx: f64,
    /// Synced velocity y, px/s.
    pub vy: f64,
}

/// What the scene hands the camera each frame that runs (steps 3-5 of the frame order).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FrameInput {
    /// `delta / 1000` of the frame, raw (NOT clamped to 0.1, scene.md 3.10).
    pub dt_s: f64,
    /// The kart the local player drives, if any.
    pub kart: Option<DriveInput>,
    /// The local player's interpolated position (`x ?? tx`), `None` when unknown.
    pub player: Option<(f64, f64)>,
    /// The local player's id, `None` when not yet known (`viewerIdentity` has not arrived).
    pub player_id: Option<i64>,
    /// The viewer setting `cameraFollow` (follow unless it is exactly `false`).
    pub follow_enabled: bool,
}

/// Phaser-like camera state plus the scene's camera bookkeeping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Zoom (1 = one CSS px per world px). Written only by [`Camera::apply_zoom`] after the first layout.
    pub zoom: f64,
    /// Scroll x: the world x of the viewport's top-left in unzoomed space (`mid = scroll + W/2`).
    pub scroll_x: f64,
    /// Scroll y.
    pub scroll_y: f64,
    /// Viewport width, CSS px.
    pub width: f64,
    /// Viewport height, CSS px.
    pub height: f64,
    /// Following the local player right now (`None` while detached, switched off or with no target).
    pub follow: Option<Follow>,
    /// The zoom the viewer chose with the wheel, before the speed widening.
    pub base_zoom: f64,
    /// How far the view is widened for speed, 1 = not at all.
    pub drive_zoom: f64,
    /// Map size in px (`officeW`, `officeH`), 0 before the first layout.
    pub office_w: f64,
    /// Map height in px.
    pub office_h: f64,
    /// Pan bounds; `None` until the first layout (Phaser's default camera has none).
    pub bounds: Option<Bounds>,
    /// The first layout has framed the camera (`cameraInitialized`).
    pub initialised: bool,
    /// Whether a drag has detached the follow camera (`cameraFollowDetached`).
    pub detached: bool,
    /// The character position recorded at detach (`cameraDetachAt`).
    pub detach_at: Option<(f64, f64)>,
    /// Whether a kart was driven at the last frame (`wasDriving`).
    pub was_driving: bool,
    /// The driven kart's speed in px/s at the last frame (`driveSpeed`).
    pub drive_speed: f64,
}

impl Camera {
    /// A camera in Phaser's default state: zoom 1, scroll 0, no bounds, base zoom 1.5.
    pub fn new(width: f64, height: f64) -> Self {
        Self {
            zoom: 1.0,
            scroll_x: 0.0,
            scroll_y: 0.0,
            width,
            height,
            follow: None,
            base_zoom: DEFAULT_ZOOM,
            drive_zoom: 1.0,
            office_w: 0.0,
            office_h: 0.0,
            bounds: None,
            initialised: false,
            detached: false,
            detach_at: None,
            was_driving: false,
            drive_speed: 0.0,
        }
    }

    /// The renderer's view of this camera: `(scroll_x, scroll_y, zoom)`.
    pub fn view(&self) -> (f64, f64, f64) {
        (self.scroll_x, self.scroll_y, self.zoom)
    }

    /// World point under the viewport centre (`midPoint`).
    pub fn mid_point(&self) -> (f64, f64) {
        (
            self.scroll_x + self.width * 0.5,
            self.scroll_y + self.height * 0.5,
        )
    }

    /// `worldView` as `(x, y, w, h)`: `rect(mid - W/(2z), mid - H/(2z), W/z, H/z)`.
    pub fn world_view(&self) -> (f64, f64, f64, f64) {
        let (mx, my) = self.mid_point();
        let dw = self.width / self.zoom;
        let dh = self.height / self.zoom;
        (mx - dw / 2.0, my - dh / 2.0, dw, dh)
    }

    /// `BaseCamera.clampX` with this camera's zoom and bounds (`None` bounds leave the value alone).
    pub fn clamp_x(&self, x: f64) -> f64 {
        match self.bounds {
            Some(b) => clamp(x, b.x, b.width, self.width, self.zoom),
            None => x,
        }
    }

    /// `BaseCamera.clampY`.
    pub fn clamp_y(&self, y: f64) -> f64 {
        match self.bounds {
            Some(b) => clamp(y, b.y, b.height, self.height, self.zoom),
            None => y,
        }
    }

    /// `Camera.setZoom`: a zero zoom becomes 0.001 (Phaser's guard).
    pub fn set_zoom_raw(&mut self, z: f64) {
        self.zoom = if z == 0.0 { 0.001 } else { z };
    }

    /// `BaseCamera.setBounds(x, y, w, h)` without `centerOn`: stores the bounds and re-clamps the scroll.
    pub fn set_bounds(&mut self, b: Bounds) {
        self.bounds = Some(b);
        self.scroll_x = self.clamp_x(self.scroll_x);
        self.scroll_y = self.clamp_y(self.scroll_y);
    }

    /// `BaseCamera.centerOn(x, y)`: instantaneous, clamped to the bounds when there are any.
    pub fn center_on(&mut self, x: f64, y: f64) {
        self.scroll_x = self.clamp_x(x - self.width * 0.5);
        self.scroll_y = self.clamp_y(y - self.height * 0.5);
    }

    /// The scheduler's question for a FOLLOWING camera: it re-centres on the followed pawn's DRAWN
    /// position every frame, so while that pawn eases towards its target the whole scene shifts under
    /// it, even though the pawn itself stays at the middle of the screen. True when the scroll the
    /// camera would have centred on the drawn position and the one for the target differ by a visible
    /// amount ([`crate::interp::visible_change`], clamps to the bounds included). False when not
    /// following (detached, switched off, no target).
    pub fn follow_converging(&self, drawn: (f64, f64), target: (f64, f64)) -> bool {
        if self.follow.is_none() {
            return false;
        }
        let mut from = *self;
        from.center_on(drawn.0, drawn.1);
        let mut to = *self;
        to.center_on(target.0, target.1);
        crate::interp::visible_change(from.scroll_x, to.scroll_x, 0.0, self.zoom)
            || crate::interp::visible_change(from.scroll_y, to.scroll_y, 0.0, self.zoom)
    }

    /// `Camera.preRender`'s clamp: the scroll is clamped again once per rendered frame.
    pub fn pre_render(&mut self) {
        self.scroll_x = self.clamp_x(self.scroll_x);
        self.scroll_y = self.clamp_y(self.scroll_y);
    }

    /// `minZoom()`: far enough out to see the whole map, never past 1 on a map that fits.
    pub fn min_zoom(&self) -> f64 {
        min_zoom(self.office_w, self.office_h, self.width, self.height)
    }

    /// `applyCameraBounds`: the pan bounds for the current zoom and map (RENDER-04, SCENE-43).
    pub fn apply_bounds(&mut self, driving: bool) {
        let view_w = self.width / self.zoom;
        let view_h = self.height / self.zoom;
        self.set_bounds(bounds(
            self.office_w,
            self.office_h,
            view_w,
            view_h,
            driving,
        ));
    }

    /// `applyZoom`: the ONLY writer of the camera zoom once a layout exists.
    pub fn apply_zoom(&mut self, driving: bool) {
        let want = clamp_zoom(self.base_zoom * self.drive_zoom, self.min_zoom());
        if (self.zoom - want).abs() < ZOOM_WRITE_EPSILON {
            return;
        }
        self.set_zoom_raw(want);
        self.apply_bounds(driving);
    }

    /// `fitCamera(w, h)` on every layout: stores the map size; ONLY on the first layout sets zoom to
    /// 1.5 and centres on the map; always re-applies the bounds. A live re-push does not move the camera.
    pub fn on_layout(&mut self, map_w_px: f64, map_h_px: f64, driving: bool) {
        self.office_w = map_w_px;
        self.office_h = map_h_px;
        if !self.initialised {
            self.base_zoom = DEFAULT_ZOOM;
            self.set_zoom_raw(DEFAULT_ZOOM);
            self.center_on(map_w_px / 2.0, map_h_px / 2.0);
            self.initialised = true;
        }
        self.apply_bounds(driving);
    }

    /// A new camera for a new zone visit (RENDER-52): zoom returns to 1.5 on the first layout.
    pub fn reset_for_zone(&mut self) {
        *self = Self::new(self.width, self.height);
    }

    /// Window resize: the bounds are recomputed, zoom and centre are left alone.
    pub fn resize(&mut self, width: f64, height: f64, driving: bool) {
        self.width = width;
        self.height = height;
        self.apply_bounds(driving);
    }

    /// One wheel event (`OfficeScene.ts:2143-2158`), `pointer` in canvas coordinates. One step per event,
    /// whatever its magnitude; the factor depends only on the SIGN of `delta_y`. A `delta_y` of exactly
    /// zero does not zoom (DEV-24). Returns whether the camera zoom changed.
    pub fn wheel(
        &mut self,
        pointer: (f64, f64),
        delta_x: f64,
        delta_y: f64,
        driving: bool,
    ) -> bool {
        let Some(next) = wheel_step(self.base_zoom, delta_x, delta_y) else {
            return false;
        };
        let before = self.zoom;
        self.base_zoom = clamp_zoom(next, self.min_zoom());
        self.apply_zoom(driving);
        let after = self.zoom;
        if after == before {
            return false;
        }
        let half_w = self.width / 2.0;
        let half_h = self.height / 2.0;
        let k = 1.0 / before - 1.0 / after;
        // `setScroll` does not clamp; the clamp happens at the next `pre_render`.
        self.scroll_x += (pointer.0 - half_w) * k;
        self.scroll_y += (pointer.1 - half_h) * k;
        true
    }

    /// Drag pan: `scroll -= pointer delta / zoom`. Writes the scroll directly; the clamp happens at
    /// the next [`Camera::pre_render`], as in Phaser.
    pub fn drag_by(&mut self, dx_px: f64, dy_px: f64) {
        self.scroll_x -= dx_px / self.zoom;
        self.scroll_y -= dy_px / self.zoom;
    }

    /// The drag has moved past the click-drift threshold: detach the follow camera, remembering the
    /// CHARACTER's interpolated position (`playerPosition`, even while driving). A second call while
    /// detached keeps the first position.
    pub fn detach(&mut self, player: Option<(f64, f64)>) {
        if !self.detached {
            self.detached = true;
            self.detach_at = player;
        }
    }

    /// Turning "Camera follows you" on clears the detach so the camera re-centres at once.
    pub fn reattach(&mut self) {
        self.detached = false;
        self.detach_at = None;
    }

    /// Steps 3-5 of the frame order: re-apply bounds when driving flipped, ease the drive zoom,
    /// then the follow camera. Kart interpolation MUST already have run this frame.
    pub fn update(&mut self, input: &FrameInput) {
        let driving_now = input.kart.is_some();
        if driving_now != self.was_driving {
            self.was_driving = driving_now;
            self.apply_bounds(driving_now);
        }
        // updateDriveCamera
        self.drive_speed = input.kart.map_or(0.0, |k| k.vx.hypot(k.vy));
        let target = if input.kart.is_some() {
            speed_zoom(self.drive_speed, DRIVE_MAX_SPEED)
        } else {
            1.0
        };
        self.drive_zoom = ease_towards(
            self.drive_zoom,
            target,
            input.dt_s,
            SPEED_ZOOM_EASE_PER_SEC,
            EASE_EPSILON,
        );
        self.apply_zoom(driving_now);
        // follow
        self.follow = None;
        if !input.follow_enabled {
            return;
        }
        let pos = match input.kart {
            Some(k) => Some(look_ahead(
                k.x,
                k.y,
                k.draw_heading,
                self.drive_speed,
                DRIVE_MAX_SPEED,
                f64::from(TILE_SIZE),
            )),
            None => input.player,
        };
        let Some((px, py)) = pos else {
            return;
        };
        if self.detached {
            let reattach = match self.detach_at {
                None => true,
                Some((ax, ay)) => {
                    (px - ax).abs() > FOLLOW_REATTACH_PX || (py - ay).abs() > FOLLOW_REATTACH_PX
                }
            };
            if reattach {
                self.detached = false;
                self.detach_at = None;
            }
        }
        if !self.detached {
            self.center_on(px, py);
            if let Some(id) = input.player_id {
                self.follow = Some(Follow {
                    target: id,
                    driving: driving_now,
                });
            }
        }
    }

    /// `worldToScreen`, hung off the camera centre (`driveCamera.ts:106-111`).
    pub fn world_to_screen(&self, wx: f64, wy: f64) -> (f64, f64) {
        let (mx, my) = self.mid_point();
        world_to_screen(self.width, self.height, mx, my, self.zoom, wx, wy)
    }

    /// The inverse of [`Camera::world_to_screen`].
    pub fn screen_to_world(&self, sx: f64, sy: f64) -> (f64, f64) {
        let (mx, my) = self.mid_point();
        (
            mx + (sx - self.width / 2.0) / self.zoom,
            my + (sy - self.height / 2.0) / self.zoom,
        )
    }
}

/// `Phaser.Math.Clamp(v, min, max)` as the client writes it: `Math.max(min, Math.min(max, v))`.
fn clamp_zoom(v: f64, min: f64) -> f64 {
    // Phaser.Math.Clamp: Math.max(min, Math.min(max, value)).
    js::max(min, js::min(MAX_ZOOM, v))
}

/// `minZoom()` (`OfficeScene.ts:2080-2084`): `officeW/H <= 0 -> 1`; else
/// `max(0.2, min(1, min(W/officeW, H/officeH)))`.
pub fn min_zoom(office_w: f64, office_h: f64, view_w: f64, view_h: f64) -> f64 {
    if office_w <= 0.0 || office_h <= 0.0 {
        return 1.0;
    }
    let fit = js::min(view_w / office_w, view_h / office_h);
    js::max(MIN_ZOOM_FLOOR, js::min(1.0, fit))
}

/// The camera's pan bounds (`cameraBounds`, `driveCamera.ts:131-144`). `view_w` and `view_h` are the
/// viewport divided by the zoom; the bounds are at least view-sized, centred on the map, with a
/// half-screen overscroll when the map is larger than the view or while driving.
pub fn bounds(office_w: f64, office_h: f64, view_w: f64, view_h: f64, driving: bool) -> Bounds {
    let overscroll_x = if !driving && view_w >= office_w {
        0.0
    } else {
        view_w / 2.0
    };
    let overscroll_y = if !driving && view_h >= office_h {
        0.0
    } else {
        view_h / 2.0
    };
    let width = js::max(office_w + overscroll_x * 2.0, view_w);
    let height = js::max(office_h + overscroll_y * 2.0, view_h);
    Bounds {
        x: office_w / 2.0 - width / 2.0,
        y: office_h / 2.0 - height / 2.0,
        width,
        height,
    }
}

/// Phaser's scroll clamp (`BaseCamera.clampX`, Y is symmetric). `view` is the viewport size in CSS
/// px (`width`), `bound_min`/`bound_len` the bounds on that axis. When the bounds are smaller than
/// the view both ends collapse onto the first value and the camera is pinned.
pub fn clamp(scroll: f64, bound_min: f64, bound_len: f64, view: f64, zoom: f64) -> f64 {
    let dw = view / zoom;
    let bx = bound_min + (dw - view) / 2.0;
    let bmax = js::max(bx, bx + bound_len - dw);
    if scroll < bx {
        bx
    } else if scroll > bmax {
        bmax
    } else {
        scroll
    }
}

/// How near top speed, 0..1 (`speedFraction`): clamped at both ends; a missing or negative top speed gives 0.
pub fn speed_fraction(speed: f64, max_speed: f64) -> f64 {
    if max_speed.is_nan() || max_speed <= 0.0 {
        return 0.0;
    }
    js::max(0.0, js::min(1.0, speed / max_speed))
}

/// Where the camera centres while driving (`lookAheadPoint`): ahead of the kart along its heading, in
/// proportion to speed. `speed` and `max_speed` are px/s.
pub fn look_ahead(
    x: f64,
    y: f64,
    heading: f64,
    speed: f64,
    max_speed: f64,
    tile_size: f64,
) -> (f64, f64) {
    let lead = speed_fraction(speed, max_speed) * LOOK_AHEAD_TILES * tile_size;
    (x + heading.cos() * lead, y + heading.sin() * lead)
}

/// The zoom FACTOR for a speed (`speedZoom`): 1 at rest, [`SPEED_ZOOM_MIN`] flat out.
pub fn speed_zoom(speed: f64, max_speed: f64) -> f64 {
    1.0 - (1.0 - SPEED_ZOOM_MIN) * speed_fraction(speed, max_speed)
}

/// Eases `from` towards `to` at `per_sec`, snapping once within `epsilon` (`easeTowards`).
pub fn ease_towards(from: f64, to: f64, dt: f64, per_sec: f64, epsilon: f64) -> f64 {
    let k = js::min(1.0, js::max(0.0, dt) * per_sec);
    let next = from + (to - from) * k;
    if (next - to).abs() < epsilon {
        to
    } else {
        next
    }
}

/// World pixels to screen pixels about the camera centre (`worldToScreen`).
pub fn world_to_screen(
    width: f64,
    height: f64,
    centre_x: f64,
    centre_y: f64,
    zoom: f64,
    wx: f64,
    wy: f64,
) -> (f64, f64) {
    (
        width / 2.0 + (wx - centre_x) * zoom,
        height / 2.0 + (wy - centre_y) * zoom,
    )
}

/// One wheel step per event: the new (UNCLAMPED) base zoom, or `None` when the event must not zoom.
/// The factor depends only on the sign of `delta_y` (0.9 for positive, 1.1 otherwise); magnitude and
/// `deltaMode` are ignored. A horizontal-only event (`delta_y == 0`) does not zoom (DEV-24; the
/// TypeScript took the 1.1 branch). A NaN `delta_y` is not a wheel event either.
pub fn wheel_step(zoom: f64, delta_x: f64, delta_y: f64) -> Option<f64> {
    let _ = delta_x;
    if delta_y == 0.0 || delta_y.is_nan() {
        return None;
    }
    Some(
        zoom * if delta_y > 0.0 {
            WHEEL_OUT_FACTOR
        } else {
            WHEEL_IN_FACTOR
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_03_horizontal_wheel_does_not_zoom() {
        assert_eq!(wheel_step(1.0, 5.0, 0.0), None);
        assert_eq!(wheel_step(1.0, 5.0, -0.0), None);
        let mut c = Camera::new(1400.0, 813.0);
        c.on_layout(896.0, 512.0, false);
        let before = c;
        assert!(!c.wheel((10.0, 10.0), 40.0, 0.0, false));
        assert_eq!(c, before);
    }

    #[test]
    fn wheel_factor_depends_on_the_sign_only() {
        assert_eq!(wheel_step(2.0, 0.0, 1.0), Some(2.0 * 0.9));
        assert_eq!(wheel_step(2.0, 0.0, 120.0), Some(2.0 * 0.9));
        assert_eq!(wheel_step(2.0, 0.0, -1.0), Some(2.0 * 1.1));
        assert_eq!(wheel_step(2.0, 0.0, -300.0), Some(2.0 * 1.1));
    }

    #[test]
    fn first_layout_frames_the_map_once() {
        let mut c = Camera::new(1400.0, 813.0);
        c.on_layout(896.0, 912.0, false);
        assert_eq!(c.base_zoom, 1.5);
        assert_eq!(c.zoom, 1.5);
        assert!(c.initialised);
        let (mx, my) = c.mid_point();
        assert!(
            (mx - 448.0).abs() < 1e-9 && (my - 456.0).abs() < 1e-9,
            "{mx} {my}"
        );
        // A live re-push of a bigger map moves neither zoom nor position.
        let (sx, sy) = (c.scroll_x, c.scroll_y);
        c.on_layout(1792.0, 912.0, false);
        assert_eq!((c.zoom, c.scroll_x, c.scroll_y), (1.5, sx, sy));
    }

    #[test]
    fn min_zoom_rules() {
        assert_eq!(min_zoom(0.0, 100.0, 1400.0, 813.0), 1.0);
        assert_eq!(min_zoom(100.0, 100.0, 1400.0, 813.0), 1.0);
        assert!((min_zoom(2688.0, 1664.0, 1400.0, 813.0) - 813.0 / 1664.0).abs() < 1e-12);
        assert_eq!(min_zoom(1e9, 1e9, 1400.0, 813.0), 0.2);
    }
}
