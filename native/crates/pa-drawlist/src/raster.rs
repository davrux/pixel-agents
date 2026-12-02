//! A small RGBA canvas for the boxes that frame overlay text (chat bubbles, the kart prompt).
//!
//! The TypeScript draws those as DOM elements (`border-radius`, `border`, `box-shadow`); native
//! has no DOM, so the box is drawn here with a one-pixel anti-aliased edge and the text image
//! pa-text produced is composited over it. Everything is straight RGBA8 in and out.

use pa_media::RgbaImage;

/// A premultiplied floating point canvas, so stacked passes do not lose bits.
pub(crate) struct Canvas {
    pub w: u32,
    pub h: u32,
    px: Vec<[f32; 4]>,
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Canvas {
        Canvas {
            w,
            h,
            px: vec![[0.0; 4]; w as usize * h as usize],
        }
    }

    fn over(&mut self, x: i64, y: i64, src: [f32; 4]) {
        if x < 0 || y < 0 || x >= i64::from(self.w) || y >= i64::from(self.h) {
            return;
        }
        let d = &mut self.px[y as usize * self.w as usize + x as usize];
        let k = 1.0 - src[3];
        for i in 0..4 {
            d[i] = src[i] + d[i] * k;
        }
    }

    /// Fills the rounded rectangle `(x, y, w, h)` with corner radius `r`, anti-aliased by one
    /// pixel, in a straight RGBA colour scaled by `alpha`.
    pub fn round_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        color: [u8; 4],
        alpha: f32,
    ) {
        let [cr, cg, cb, ca] = color.map(|c| f32::from(c) / 255.0);
        let a0 = ca * alpha;
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let (hx, hy) = (w / 2.0, h / 2.0);
        let r = r.min(hx).min(hy).max(0.0);
        let (x0, x1) = (
            (x.floor() as i64).max(0),
            ((x + w).ceil() as i64).min(i64::from(self.w)),
        );
        let (y0, y1) = (
            (y.floor() as i64).max(0),
            ((y + h).ceil() as i64).min(i64::from(self.h)),
        );
        for py in y0..y1 {
            for px in x0..x1 {
                let (dx, dy) = ((px as f32 + 0.5 - cx).abs(), (py as f32 + 0.5 - cy).abs());
                let (qx, qy) = (dx - (hx - r), dy - (hy - r));
                let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
                let inside = qx.max(qy).min(0.0);
                let sd = outside + inside - r;
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = a0 * cov;
                    self.over(px, py, [cr * a, cg * a, cb * a, a]);
                }
            }
        }
    }

    /// Composites a straight RGBA image with its top-left at `(x, y)`.
    pub fn blit(&mut self, img: &RgbaImage, x: i32, y: i32) {
        for row in 0..img.height {
            for col in 0..img.width {
                let p = img.get(col, row);
                if p[3] == 0 {
                    continue;
                }
                let a = f32::from(p[3]) / 255.0;
                self.over(
                    i64::from(x) + i64::from(col),
                    i64::from(y) + i64::from(row),
                    [
                        f32::from(p[0]) / 255.0 * a,
                        f32::from(p[1]) / 255.0 * a,
                        f32::from(p[2]) / 255.0 * a,
                        a,
                    ],
                );
            }
        }
    }

    pub fn into_image(self) -> RgbaImage {
        let mut pixels = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            let a = p[3];
            if a <= 0.0 {
                pixels.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            for c in &p[..3] {
                pixels.push(((c / a).clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            }
            pixels.push((a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        }
        RgbaImage {
            width: self.w,
            height: self.h,
            pixels,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rounded_rect_is_opaque_inside_and_clear_at_the_corner() {
        let mut c = Canvas::new(20, 12);
        c.round_rect(0.0, 0.0, 20.0, 12.0, 6.0, [10, 20, 30, 255], 1.0);
        let img = c.into_image();
        assert_eq!(img.get(10, 6), [10, 20, 30, 255]);
        assert_eq!(img.get(0, 0)[3], 0, "the corner is cut");
        assert_eq!(img.get(10, 0), [10, 20, 30, 255]);
    }

    #[test]
    fn a_blit_keeps_the_colour_over_a_fill() {
        let mut c = Canvas::new(4, 4);
        c.round_rect(0.0, 0.0, 4.0, 4.0, 0.0, [255, 255, 255, 255], 1.0);
        let mut t = RgbaImage::new(1, 1);
        t.pixels.copy_from_slice(&[0, 0, 0, 255]);
        c.blit(&t, 2, 2);
        let img = c.into_image();
        assert_eq!(img.get(2, 2), [0, 0, 0, 255]);
        assert_eq!(img.get(1, 1), [255, 255, 255, 255]);
    }
}
