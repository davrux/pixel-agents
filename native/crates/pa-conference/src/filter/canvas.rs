//! The three generated backgrounds of `videoFilters.ts` (`paintBlue`, `paintOffice`, `paintSpace`;
//! conference.md 3.9), drawn on a small CPU canvas that does just what they use: filled and
//! stroked axis-aligned rectangles, rotated ellipses, linear and radial gradients, source-over
//! with anti-aliased edges.
//!
//! Chromium's canvas rounds to 8-bit premultiplied between operations and dithers nothing; this
//! one keeps floats until the end, so pixels differ by a level or two (`tests/backgrounds.rs`
//! states the tolerance against the recorded canvas output). The starfield is integer arithmetic
//! (an LCG) and its positions, sizes and alphas are exact.

use pa_media::RgbaImage;

/// One colour stop: position, RGB 0..255, alpha 0..1.
type Stop = (f32, [f32; 3], f32);

enum Paint<'a> {
    Solid([f32; 3], f32),
    Linear {
        p0: (f32, f32),
        p1: (f32, f32),
        stops: &'a [Stop],
    },
    Radial {
        c: (f32, f32),
        r0: f32,
        r1: f32,
        stops: &'a [Stop],
    },
}

fn gradient_at(stops: &[Stop], t: f32) -> ([f32; 3], f32) {
    let t = t.clamp(0.0, 1.0);
    let mut prev = stops[0];
    if t <= prev.0 {
        return (prev.1, prev.2);
    }
    for &next in &stops[1..] {
        if t <= next.0 {
            let span = next.0 - prev.0;
            let k = if span <= 0.0 {
                1.0
            } else {
                (t - prev.0) / span
            };
            let mix = |a: f32, b: f32| a + (b - a) * k;
            return (
                [
                    mix(prev.1[0], next.1[0]),
                    mix(prev.1[1], next.1[1]),
                    mix(prev.1[2], next.1[2]),
                ],
                mix(prev.2, next.2),
            );
        }
        prev = next;
    }
    (prev.1, prev.2)
}

impl Paint<'_> {
    fn at(&self, x: f32, y: f32) -> ([f32; 3], f32) {
        match self {
            Paint::Solid(c, a) => (*c, *a),
            Paint::Linear { p0, p1, stops } => {
                let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
                let len2 = dx * dx + dy * dy;
                let t = if len2 > 0.0 {
                    ((x - p0.0) * dx + (y - p0.1) * dy) / len2
                } else {
                    0.0
                };
                gradient_at(stops, t)
            }
            Paint::Radial { c, r0, r1, stops } => {
                let d = ((x - c.0).powi(2) + (y - c.1).powi(2)).sqrt();
                let t = if r1 > r0 { (d - r0) / (r1 - r0) } else { 0.0 };
                gradient_at(stops, t)
            }
        }
    }
}

/// An opaque RGB canvas with float precision.
struct Canvas {
    w: usize,
    h: usize,
    px: Vec<f32>,
}

fn hex(rgb: u32) -> [f32; 3] {
    [
        ((rgb >> 16) & 255) as f32,
        ((rgb >> 8) & 255) as f32,
        (rgb & 255) as f32,
    ]
}

impl Canvas {
    fn new(w: u32, h: u32) -> Self {
        Self {
            w: w as usize,
            h: h as usize,
            px: vec![0.0; w as usize * h as usize * 3],
        }
    }

    fn blend(&mut self, x: usize, y: usize, rgb: [f32; 3], a: f32) {
        if a <= 0.0 {
            return;
        }
        let i = (y * self.w + x) * 3;
        for k in 0..3 {
            self.px[i + k] += (rgb[k] - self.px[i + k]) * a;
        }
    }

    /// Source-over fill of the rectangle `[x0,x1] x [y0,y1]` with exact area coverage per pixel.
    fn fill_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, paint: &Paint) {
        self.fill_rect_minus(x0, y0, x1, y1, None, paint);
    }

    /// As [`fill_rect`](Self::fill_rect), less an inner rectangle (a stroke is a ring).
    fn fill_rect_minus(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        hole: Option<(f32, f32, f32, f32)>,
        paint: &Paint,
    ) {
        let px0 = x0.floor().max(0.0) as usize;
        let py0 = y0.floor().max(0.0) as usize;
        let px1 = (x1.ceil().max(0.0) as usize).min(self.w);
        let py1 = (y1.ceil().max(0.0) as usize).min(self.h);
        let overlap =
            |a0: f32, a1: f32, p: usize| (a1.min(p as f32 + 1.0) - a0.max(p as f32)).max(0.0);
        for y in py0..py1 {
            let cy = overlap(y0, y1, y);
            let hy = hole.map_or(0.0, |h| overlap(h.1, h.3, y));
            for x in px0..px1 {
                let cx = overlap(x0, x1, x);
                let hx = hole.map_or(0.0, |h| overlap(h.0, h.2, x));
                let cov = cx * cy - hx * hy;
                if cov > 0.0 {
                    let (rgb, a) = paint.at(x as f32 + 0.5, y as f32 + 0.5);
                    self.blend(x, y, rgb, a * cov);
                }
            }
        }
    }

    fn stroke_rect(&mut self, x: f32, y: f32, w: f32, h: f32, lw: f32, paint: &Paint) {
        let o = lw / 2.0;
        self.fill_rect_minus(
            x - o,
            y - o,
            x + w + o,
            y + h + o,
            Some((x + o, y + o, x + w - o, y + h - o)),
            paint,
        );
    }

    /// A filled rotated ellipse (`ctx.ellipse(cx, cy, rx, ry, angle, 0, 2pi)`), 8x8 supersampled.
    fn fill_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, angle: f32, paint: &Paint) {
        let (s, c) = angle.sin_cos();
        // Bounding box of the rotated ellipse.
        let ex = ((rx * c).powi(2) + (ry * s).powi(2)).sqrt();
        let ey = ((rx * s).powi(2) + (ry * c).powi(2)).sqrt();
        let (x0, x1) = (
            (cx - ex).floor().max(0.0) as usize,
            ((cx + ex).ceil() as usize).min(self.w),
        );
        let (y0, y1) = (
            (cy - ey).floor().max(0.0) as usize,
            ((cy + ey).ceil() as usize).min(self.h),
        );
        const N: usize = 8;
        for y in y0..y1 {
            for x in x0..x1 {
                let mut inside = 0;
                for sy in 0..N {
                    for sx in 0..N {
                        let px = x as f32 + (sx as f32 + 0.5) / N as f32 - cx;
                        let py = y as f32 + (sy as f32 + 0.5) / N as f32 - cy;
                        let u = px * c + py * s;
                        let v = -px * s + py * c;
                        if (u / rx).powi(2) + (v / ry).powi(2) <= 1.0 {
                            inside += 1;
                        }
                    }
                }
                if inside > 0 {
                    let (rgb, a) = paint.at(x as f32 + 0.5, y as f32 + 0.5);
                    self.blend(x, y, rgb, a * inside as f32 / (N * N) as f32);
                }
            }
        }
    }

    fn finish(self) -> RgbaImage {
        let mut img = RgbaImage::new(self.w as u32, self.h as u32);
        for (dst, src) in img.pixels.chunks_exact_mut(4).zip(self.px.chunks_exact(3)) {
            dst[0] = src[0].round().clamp(0.0, 255.0) as u8;
            dst[1] = src[1].round().clamp(0.0, 255.0) as u8;
            dst[2] = src[2].round().clamp(0.0, 255.0) as u8;
            dst[3] = 255;
        }
        img
    }
}

/// `vignette`: darkens the edges so a keyed-in person does not look pasted on.
fn vignette(c: &mut Canvas, w: f32, h: f32, strength: f32) {
    let black = [0.0, 0.0, 0.0];
    let stops = [(0.0, black, 0.0), (1.0, black, strength)];
    c.fill_rect(
        0.0,
        0.0,
        w,
        h,
        &Paint::Radial {
            c: (w / 2.0, h / 2.0),
            r0: w.min(h) * 0.2,
            r1: w.max(h) * 0.72,
            stops: &stops,
        },
    );
}

/// `paintBlue`.
pub fn paint_blue(wi: u32, hi: u32) -> RgbaImage {
    let (w, h) = (wi as f32, hi as f32);
    let mut c = Canvas::new(wi, hi);
    let base = [
        (0.0, hex(0x2f66b0), 1.0),
        (0.55, hex(0x1d3f74), 1.0),
        (1.0, hex(0x0d1b33), 1.0),
    ];
    c.fill_rect(
        0.0,
        0.0,
        w,
        h,
        &Paint::Linear {
            p0: (0.0, 0.0),
            p1: (w * 0.3, h),
            stops: &base,
        },
    );
    let spot = [
        (0.0, [120.0, 175.0, 235.0], 0.35),
        (1.0, [120.0, 175.0, 235.0], 0.0),
    ];
    c.fill_rect(
        0.0,
        0.0,
        w,
        h,
        &Paint::Radial {
            c: (w / 2.0, h * 0.42),
            r0: 0.0,
            r1: h * 0.7,
            stops: &spot,
        },
    );
    vignette(&mut c, w, h, 0.35);
    c.finish()
}

/// `paintOffice`.
pub fn paint_office(wi: u32, hi: u32) -> RgbaImage {
    let (w, h) = (wi as f32, hi as f32);
    let mut c = Canvas::new(wi, hi);
    let wall = [
        (0.0, hex(0x3a3531), 1.0),
        (0.62, hex(0x262422), 1.0),
        (0.62001, hex(0x1b1917), 1.0),
        (1.0, hex(0x141312), 1.0),
    ];
    c.fill_rect(
        0.0,
        0.0,
        w,
        h,
        &Paint::Linear {
            p0: (0.0, 0.0),
            p1: (0.0, h),
            stops: &wall,
        },
    );
    // Pixel grid on the wall, one stroke per line as the original draws them.
    let grid = Paint::Solid([255.0, 255.0, 255.0], 0.025);
    let wall_h = h * 0.62;
    let mut x = 0.0;
    while x <= w {
        c.fill_rect(x, 0.0, x + 1.0, wall_h, &grid);
        x += 32.0;
    }
    let mut y = 0.0;
    while y <= wall_h {
        c.fill_rect(0.0, y, w, y + 1.0, &grid);
        y += 32.0;
    }
    // A framed poster ...
    let (px, py, pw, ph) = (w * 0.08, h * 0.16, w * 0.11, h * 0.22);
    c.fill_rect(px, py, px + pw, py + ph, &Paint::Solid(hex(0xc51a1b), 1.0));
    c.stroke_rect(px, py, pw, ph, 6.0, &Paint::Solid(hex(0x0a0908), 1.0));
    // ... and a plant silhouette.
    let leaf = Paint::Solid(hex(0x2f5d3a), 1.0);
    for i in 0..7 {
        let a = -std::f32::consts::FRAC_PI_2 + (i as f32 - 3.0) * 0.32;
        c.fill_ellipse(w * 0.88, h * 0.52, w * 0.012, h * 0.13, a, &leaf);
    }
    let (bx, by) = (w * 0.86, h * 0.55);
    c.fill_rect(
        bx,
        by,
        bx + w * 0.04,
        by + h * 0.09,
        &Paint::Solid(hex(0x6b4a2f), 1.0),
    );
    vignette(&mut c, w, h, 0.5);
    c.finish()
}

/// `lcg`: `s = (s * 1664525 + 1013904223) >>> 0`, value `s / 4294967296`.
pub struct Lcg(u32);

impl Lcg {
    /// Seeded as `lcg(seed)`.
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }
    /// The next value in 0..1.
    pub fn next_f64(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(self.0) / 4_294_967_296.0
    }
}

/// One star of the starfield: where, how big and how opaque, in draw order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Star {
    /// Left px.
    pub x: u32,
    /// Top px.
    pub y: u32,
    /// Side px (2, or 3 for one in ten).
    pub size: u32,
    /// The alpha as the CSS string `toFixed(2)` writes it.
    pub alpha: f32,
}

/// The 420 stars of `paintSpace`, in draw order: size test, alpha, x, y (seed `0x51a5e`).
pub fn stars(w: u32, h: u32) -> Vec<Star> {
    let mut rnd = Lcg::new(0x51a5e);
    (0..420)
        .map(|_| {
            let size = if rnd.next_f64() < 0.9 { 2 } else { 3 };
            let alpha: f32 = format!("{:.2}", 0.25 + rnd.next_f64() * 0.75)
                .parse()
                .unwrap_or(1.0);
            let x = (rnd.next_f64() * f64::from(w)).floor() as u32;
            let y = (rnd.next_f64() * f64::from(h)).floor() as u32;
            Star { x, y, size, alpha }
        })
        .collect()
}

/// `paintSpace`.
pub fn paint_space(wi: u32, hi: u32) -> RgbaImage {
    let (w, h) = (wi as f32, hi as f32);
    let mut c = Canvas::new(wi, hi);
    c.fill_rect(0.0, 0.0, w, h, &Paint::Solid(hex(0x05060b), 1.0));
    let neb = [
        (0.0, [90.0, 60.0, 160.0], 0.5),
        (0.5, [40.0, 30.0, 90.0], 0.25),
        (1.0, [5.0, 6.0, 11.0], 0.0),
    ];
    c.fill_rect(
        0.0,
        0.0,
        w,
        h,
        &Paint::Radial {
            c: (w * 0.72, h * 0.28),
            r0: 0.0,
            r1: w * 0.6,
            stops: &neb,
        },
    );
    for s in stars(wi, hi) {
        // The fill style's alpha is stored in eight bits.
        let a = (s.alpha * 255.0).round() / 255.0;
        c.fill_rect(
            s.x as f32,
            s.y as f32,
            (s.x + s.size) as f32,
            (s.y + s.size) as f32,
            &Paint::Solid([255.0, 255.0, 255.0], a),
        );
    }
    vignette(&mut c, w, h, 0.35);
    c.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conference_90_the_starfield_is_deterministic() {
        let a = stars(1280, 720);
        assert_eq!(a.len(), 420);
        assert_eq!(a, stars(1280, 720));
        assert!(
            a.iter()
                .all(|s| s.x < 1280 && s.y < 720 && (s.size == 2 || s.size == 3))
        );
        assert!(a.iter().all(|s| (0.25..=1.0).contains(&s.alpha)));
        let big = a.iter().filter(|s| s.size == 3).count();
        assert!(
            (20..70).contains(&big),
            "about one star in ten is 3 px: {big}"
        );
    }

    #[test]
    fn the_backgrounds_have_the_asked_size_and_are_opaque() {
        for img in [
            paint_blue(160, 90),
            paint_office(160, 90),
            paint_space(160, 90),
        ] {
            assert_eq!((img.width, img.height), (160, 90));
            assert!(img.pixels.chunks_exact(4).all(|p| p[3] == 255));
        }
    }
}
