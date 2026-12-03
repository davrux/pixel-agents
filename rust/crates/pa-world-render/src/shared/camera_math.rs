//! Phaser's camera, as the Phaser client uses it (render.md §3.2, scene.md §3.10): a zoom about the
//! viewport centre, a scroll in unzoomed space, Phaser's exact bounds clamp, `minZoom` and the
//! bounds rule of `driveCamera.ts::cameraBounds`.

use super::constants::MAX_ZOOM;

/// `minZoom()` (`OfficeScene.ts:2080`): the whole map fits, never more than 1, never below 0.2.
pub fn min_zoom(view_w: f32, view_h: f32, office_w: f32, office_h: f32) -> f32 {
    if office_w <= 0.0 || office_h <= 0.0 {
        return 1.0;
    }
    (view_w / office_w).min(view_h / office_h).clamp(0.2, 1.0)
}

/// The wheel step: one per event whatever its magnitude; `dy == 0` zooms IN (the TS quirk kept).
pub fn wheel_zoom(base: f32, dy: f32, min: f32) -> f32 {
    (base * if dy > 0.0 { 0.9 } else { 1.1 }).clamp(min, MAX_ZOOM)
}

/// A bounds rectangle in world px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// `cameraBounds`: centred on the map, at least a view, half a screen of overscroll when the map
/// is larger than the view or while driving.
pub fn camera_bounds(view_w: f32, view_h: f32, zoom: f32, office_w: f32, office_h: f32, driving: bool) -> Bounds {
    let vw = view_w / zoom;
    let vh = view_h / zoom;
    let ox = if !driving && vw >= office_w { 0.0 } else { vw / 2.0 };
    let oy = if !driving && vh >= office_h { 0.0 } else { vh / 2.0 };
    let w = (office_w + 2.0 * ox).max(vw);
    let h = (office_h + 2.0 * oy).max(vh);
    Bounds {
        x: office_w / 2.0 - w / 2.0,
        y: office_h / 2.0 - h / 2.0,
        w,
        h,
    }
}

/// `BaseCamera.clampX/Y`: one axis of the scroll (`view` = viewport size in screen px).
pub fn clamp_axis(scroll: f32, view: f32, zoom: f32, b0: f32, bsize: f32) -> f32 {
    let dw = view / zoom;
    let bx = b0 + (dw - view) / 2.0;
    let bmax = bx.max(bx + bsize - dw);
    scroll.clamp(bx, bmax)
}

/// The camera state of the Phaser client: zoom and scroll, plus the bounds it clamps to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cam {
    pub zoom: f32,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub bounds: Option<Bounds>,
}

impl Default for Cam {
    fn default() -> Self {
        Cam {
            zoom: 1.0,
            scroll_x: 0.0,
            scroll_y: 0.0,
            bounds: None,
        }
    }
}

impl Cam {
    /// The world point under the viewport centre.
    pub fn mid(&self, view_w: f32, view_h: f32) -> (f32, f32) {
        (self.scroll_x + view_w / 2.0, self.scroll_y + view_h / 2.0)
    }

    pub fn clamp(&mut self, view_w: f32, view_h: f32) {
        if let Some(b) = self.bounds {
            self.scroll_x = clamp_axis(self.scroll_x, view_w, self.zoom, b.x, b.w);
            self.scroll_y = clamp_axis(self.scroll_y, view_h, self.zoom, b.y, b.h);
        }
    }

    /// `centerOn`.
    pub fn center_on(&mut self, x: f32, y: f32, view_w: f32, view_h: f32) {
        self.scroll_x = x - view_w / 2.0;
        self.scroll_y = y - view_h / 2.0;
        self.clamp(view_w, view_h);
    }

    /// Screen (CSS px, origin top-left) → world.
    pub fn screen_to_world(&self, sx: f32, sy: f32, view_w: f32, view_h: f32) -> (f32, f32) {
        let (mx, my) = self.mid(view_w, view_h);
        (
            mx + (sx - view_w / 2.0) / self.zoom,
            my + (sy - view_h / 2.0) / self.zoom,
        )
    }

    /// World → screen (`worldToScreen`).
    pub fn world_to_screen(&self, wx: f32, wy: f32, view_w: f32, view_h: f32) -> (f32, f32) {
        let (mx, my) = self.mid(view_w, view_h);
        (
            view_w / 2.0 + (wx - mx) * self.zoom,
            view_h / 2.0 + (wy - my) * self.zoom,
        )
    }

    /// The view rectangle in world px (`worldView`).
    pub fn world_view(&self, view_w: f32, view_h: f32) -> Bounds {
        let (mx, my) = self.mid(view_w, view_h);
        let (w, h) = (view_w / self.zoom, view_h / self.zoom);
        Bounds {
            x: mx - w / 2.0,
            y: my - h / 2.0,
            w,
            h,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_map_is_pinned_to_its_centre() {
        let mut c = Cam {
            zoom: 2.0,
            ..Default::default()
        };
        c.bounds = Some(camera_bounds(800.0, 600.0, 2.0, 160.0, 160.0, false));
        c.center_on(0.0, 0.0, 800.0, 600.0);
        assert_eq!(c.mid(800.0, 600.0), (80.0, 80.0));
    }

    #[test]
    fn big_map_scrolls_with_overscroll() {
        let mut c = Cam {
            zoom: 1.0,
            ..Default::default()
        };
        c.bounds = Some(camera_bounds(400.0, 300.0, 1.0, 1600.0, 1600.0, false));
        c.center_on(-1000.0, 0.0, 400.0, 300.0);
        // Half a view of overscroll past the left edge.
        assert_eq!(c.mid(400.0, 300.0).0, 0.0);
        assert_eq!(min_zoom(400.0, 300.0, 1600.0, 1600.0), 0.2);
        assert_eq!(min_zoom(400.0, 300.0, 0.0, 0.0), 1.0);
        assert!((wheel_zoom(1.5, 0.0, 0.2) - 1.65).abs() < 1e-6);
        let (wx, wy) = c.screen_to_world(200.0, 150.0, 400.0, 300.0);
        assert_eq!(c.world_to_screen(wx, wy, 400.0, 300.0), (200.0, 150.0));
    }
}
