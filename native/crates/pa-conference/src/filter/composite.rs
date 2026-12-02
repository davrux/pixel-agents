//! The compositor: `@livekit/track-processors` 0.7.2's WebGL pipeline (`webgl/index.ts` and its
//! shader programs) written for the CPU, step for step.
//!
//! For a frame of `W x H`:
//!
//! 1. The person mask (256x256, 1 = person) becomes the *background* mask the shader wants
//!    (MediaPipe's category mask is 0 on the person; `confidence > 0.5` is the same decision,
//!    DEV-MEDIA-6), is upsampled bilinearly to `W x H`, and blurred by two 17-tap box passes
//!    (`maskBlurRadius` 8), each stored in eight bits as the GL render targets are.
//! 2. Blur filters: the frame is sampled down to `W/4 x H/4` (a bilinear fetch at texel centres),
//!    blurred by two Gaussian passes of radius `max(1, floor(radius / 4))` (sigma = radius), and
//!    sampled back up bilinearly. Image filters: the image, cover-fitted to the frame.
//! 3. The composite shader: `grad` is the screen-space gradient of the blurred mask, the edge is
//!    `smoothstep(0.5 - 2 grad, 0.5 + 2 grad, mask)`, and the output is
//!    `mix(background, frame, 1 - edge)`, opaque.
//!
//! `dFdx`/`dFdy` are taken over the 2x2 pixel quad the way a GPU does. Output is compared with the
//! real shader's, recorded in headless Chromium, in `tests/composite_oracle.rs` (SSIM).

use pa_media::RgbaImage;

use super::BgFilter;

/// Side of the mask the segmenter produces.
pub const MASK_SIDE: usize = 256;
/// `maskBlurRadius`.
const MASK_BLUR_RADIUS: i32 = 8;
/// `downsampleFactor` of the blur background.
const DOWNSAMPLE: u32 = 4;
/// The blur shader's `MAX_SAMPLES`.
const MAX_BLUR_TAPS: i32 = 16;

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if e1 <= e0 {
        // A zero gradient makes the shader's division produce +-inf, i.e. a step.
        return if x >= e0 { 1.0 } else { 0.0 };
    }
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Rounds a 0..255 value the way a render target stores it.
fn q(v: f32) -> u8 {
    (v + 0.5).floor().clamp(0.0, 255.0) as u8
}

/// Reusable buffers of one compositor, so a 30 fps camera does not allocate a frame's worth of
/// floats per frame.
#[derive(Default)]
pub struct Compositor {
    up: Vec<f32>,
    pass1: Vec<u8>,
    mask: Vec<u8>,
    small: Vec<u8>,
    small_tmp: Vec<u8>,
}

impl Compositor {
    /// A compositor with empty buffers.
    pub fn new() -> Self {
        Self::default()
    }

    /// Composites `frame` in place. `mask == None`, a mask that is not 256x256, a frame whose
    /// buffer does not match its size, or an image filter without an image all leave the frame
    /// untouched (that is `none`, CONFERENCE-92).
    pub fn composite(
        &mut self,
        frame: &mut RgbaImage,
        mask: Option<&[f32]>,
        filter: &BgFilter,
        background: Option<&RgbaImage>,
    ) {
        let (w, h) = (frame.width as usize, frame.height as usize);
        let Some(mask) = mask else { return };
        if w == 0
            || h == 0
            || mask.len() != MASK_SIDE * MASK_SIDE
            || frame.pixels.len() != w * h * 4
            || *filter == BgFilter::None
        {
            return;
        }
        // Where the background is, 0/1, as the category mask's texture reads.
        let cat: Vec<f32> = mask
            .iter()
            .map(|&p| if p > 0.5 { 0.0 } else { 1.0 })
            .collect();
        self.blurred_mask(&cat, w, h);

        let fitted;
        enum Bg<'a> {
            Image(&'a RgbaImage),
            Blur,
        }
        let bg = if let Some(radius) = filter.blur_radius() {
            self.blur_background(&frame.pixels, w, h, radius);
            Bg::Blur
        } else {
            match background {
                Some(img) if img.width as usize == w && img.height as usize == h => Bg::Image(img),
                Some(img)
                    if img.width > 0
                        && img.height > 0
                        && img.pixels.len() == img.width as usize * img.height as usize * 4 =>
                {
                    fitted = cover_fit(img, w as u32, h as u32);
                    Bg::Image(&fitted)
                }
                _ => return,
            }
        };

        let (sw, sh) = (
            (w as u32 / DOWNSAMPLE).max(1) as usize,
            (h as u32 / DOWNSAMPLE).max(1) as usize,
        );
        for y in 0..h {
            let qy = y & !1;
            let y1 = (qy + 1).min(h - 1);
            for x in 0..w {
                let qx = x & !1;
                let x1 = (qx + 1).min(w - 1);
                let m = f32::from(self.mask[y * w + x]) / 255.0;
                let dx = f32::from(self.mask[y * w + x1]) / 255.0
                    - f32::from(self.mask[y * w + qx]) / 255.0;
                let dy = f32::from(self.mask[y1 * w + x]) / 255.0
                    - f32::from(self.mask[qy * w + x]) / 255.0;
                let grad = (dx * dx + dy * dy).sqrt();
                let edge = smoothstep(0.5 - grad * 2.0, 0.5 + grad * 2.0, m);
                let i = (y * w + x) * 4;
                let b: [f32; 3] = match &bg {
                    Bg::Image(img) => [
                        f32::from(img.pixels[i]),
                        f32::from(img.pixels[i + 1]),
                        f32::from(img.pixels[i + 2]),
                    ],
                    Bg::Blur => bilinear_rgb(
                        &self.small,
                        sw,
                        sh,
                        (x as f32 + 0.5) / w as f32,
                        (y as f32 + 0.5) / h as f32,
                    ),
                };
                for k in 0..3 {
                    let f = f32::from(frame.pixels[i + k]);
                    frame.pixels[i + k] = q(f + (b[k] - f) * edge);
                }
                frame.pixels[i + 3] = 255;
            }
        }
    }

    /// Steps 1 of the module comment: `self.mask` becomes the blurred 8-bit background mask.
    fn blurred_mask(&mut self, cat: &[f32], w: usize, h: usize) {
        // Bilinear upsample of the 256x256 texture to the frame, clamp to edge.
        self.up.clear();
        self.up.resize(w * h, 0.0);
        let side = MASK_SIDE as f32;
        let xs: Vec<(usize, usize, f32)> = (0..w)
            .map(|x| {
                let s = ((x as f32 + 0.5) / w as f32 * side - 0.5).clamp(0.0, side - 1.0);
                let i0 = s.floor() as usize;
                (i0, (i0 + 1).min(MASK_SIDE - 1), s - i0 as f32)
            })
            .collect();
        for y in 0..h {
            let s = ((y as f32 + 0.5) / h as f32 * side - 0.5).clamp(0.0, side - 1.0);
            let j0 = s.floor() as usize;
            let j1 = (j0 + 1).min(MASK_SIDE - 1);
            let fy = s - j0 as f32;
            for (x, &(i0, i1, fx)) in xs.iter().enumerate() {
                let top = cat[j0 * MASK_SIDE + i0] * (1.0 - fx) + cat[j0 * MASK_SIDE + i1] * fx;
                let bot = cat[j1 * MASK_SIDE + i0] * (1.0 - fx) + cat[j1 * MASK_SIDE + i1] * fx;
                self.up[y * w + x] = top * (1.0 - fy) + bot * fy;
            }
        }
        // Pass 1: horizontal box of 17 taps over the sampled texture, stored in eight bits.
        let taps = (2 * MASK_BLUR_RADIUS + 1) as f32;
        self.pass1.clear();
        self.pass1.resize(w * h, 0);
        for y in 0..h {
            let row = &self.up[y * w..(y + 1) * w];
            let at = |i: i32| row[i.clamp(0, w as i32 - 1) as usize];
            let mut sum: f32 = (-MASK_BLUR_RADIUS..=MASK_BLUR_RADIUS).map(at).sum();
            for x in 0..w as i32 {
                self.pass1[y * w + x as usize] = q(sum / taps * 255.0);
                sum += at(x + MASK_BLUR_RADIUS + 1) - at(x - MASK_BLUR_RADIUS);
            }
        }
        // Pass 2: vertical, over the stored pass-1 texture.
        self.mask.clear();
        self.mask.resize(w * h, 0);
        for x in 0..w {
            let at = |j: i32| i32::from(self.pass1[j.clamp(0, h as i32 - 1) as usize * w + x]);
            // Signed: the window slides by adding the entering tap and removing the leaving one.
            let mut sum: i32 = (-MASK_BLUR_RADIUS..=MASK_BLUR_RADIUS).map(at).sum();
            for y in 0..h as i32 {
                self.mask[y as usize * w + x] = q(sum as f32 / taps);
                sum += at(y + MASK_BLUR_RADIUS + 1) - at(y - MASK_BLUR_RADIUS);
            }
        }
    }

    /// Step 2 for the blur filters: `self.small` becomes the blurred quarter-size frame (RGB).
    fn blur_background(&mut self, rgba: &[u8], w: usize, h: usize, radius: f32) {
        let sw = (w as u32 / DOWNSAMPLE).max(1) as usize;
        let sh = (h as u32 / DOWNSAMPLE).max(1) as usize;
        // Downsample: a bilinear fetch of the full frame at the small texel's centre.
        let mut src_rgb = Vec::with_capacity(w * h * 3);
        for p in rgba.chunks_exact(4) {
            src_rgb.extend_from_slice(&p[..3]);
        }
        self.small.clear();
        self.small.resize(sw * sh * 3, 0);
        for j in 0..sh {
            for i in 0..sw {
                let c = bilinear_rgb(
                    &src_rgb,
                    w,
                    h,
                    (i as f32 + 0.5) / sw as f32,
                    (j as f32 + 0.5) / sh as f32,
                );
                for k in 0..3 {
                    self.small[(j * sw + i) * 3 + k] = q(c[k]);
                }
            }
        }
        // Gaussian, horizontal then vertical, sigma = the radius in small texels.
        let r = ((radius / DOWNSAMPLE as f32).floor().max(1.0)) as i32;
        let n = (r as f32).ceil().min(MAX_BLUR_TAPS as f32) as i32;
        let sigma = r as f32;
        let two_sigma_sq = 2.0 * sigma * sigma;
        let weights: Vec<f32> = (-n..=n)
            .map(|o| (-((o * o) as f32) / two_sigma_sq).exp())
            .collect();
        let total: f32 = weights.iter().sum();
        self.small_tmp.clear();
        self.small_tmp.resize(sw * sh * 3, 0);
        for j in 0..sh {
            for i in 0..sw {
                for k in 0..3 {
                    let mut acc = 0.0;
                    for (t, o) in (-n..=n).enumerate() {
                        let x = (i as i32 + o).clamp(0, sw as i32 - 1) as usize;
                        acc += f32::from(self.small[(j * sw + x) * 3 + k]) * weights[t];
                    }
                    self.small_tmp[(j * sw + i) * 3 + k] = q(acc / total);
                }
            }
        }
        for j in 0..sh {
            for i in 0..sw {
                for k in 0..3 {
                    let mut acc = 0.0;
                    for (t, o) in (-n..=n).enumerate() {
                        let y = (j as i32 + o).clamp(0, sh as i32 - 1) as usize;
                        acc += f32::from(self.small_tmp[(y * sw + i) * 3 + k]) * weights[t];
                    }
                    self.small[(j * sw + i) * 3 + k] = q(acc / total);
                }
            }
        }
    }
}

/// A bilinear fetch at normalised coordinates, clamp to edge (`LINEAR` + `CLAMP_TO_EDGE`).
fn bilinear_rgb(img: &[u8], w: usize, h: usize, u: f32, v: f32) -> [f32; 3] {
    let sx = (u * w as f32 - 0.5).clamp(0.0, w as f32 - 1.0);
    let sy = (v * h as f32 - 0.5).clamp(0.0, h as f32 - 1.0);
    let (x0, y0) = (sx.floor() as usize, sy.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
    let mut out = [0.0; 3];
    for (k, o) in out.iter_mut().enumerate() {
        let p = |x: usize, y: usize| f32::from(img[(y * w + x) * 3 + k]);
        let top = p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx;
        let bot = p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx;
        *o = top * (1.0 - fy) + bot * fy;
    }
    out
}

/// Composites one camera frame with a 256x256 person mask (blur or a background image), in place.
/// `mask == None` (segmenter unavailable) leaves the frame untouched, i.e. `none`.
pub fn composite_filter(
    frame: &mut RgbaImage,
    mask: Option<&[f32]>,
    filter: &BgFilter,
    background: Option<&RgbaImage>,
) {
    Compositor::new().composite(frame, mask, filter, background);
}

/// `resizeImageToCover` (and the custom background's cover-fit, CONFERENCE-90): the centred crop
/// of the image that has the target's aspect, scaled to the target (area average down, bilinear
/// up).
pub fn cover_fit(src: &RgbaImage, tw: u32, th: u32) -> RgbaImage {
    let (sw, sh) = (src.width as f64, src.height as f64);
    let (img_aspect, target_aspect) = (sw / sh, f64::from(tw) / f64::from(th));
    let (mut sx, mut sy, mut cw, mut ch) = (0.0, 0.0, sw, sh);
    if img_aspect > target_aspect {
        cw = (sh * target_aspect).round();
        sx = ((sw - cw) / 2.0).round();
    } else if img_aspect < target_aspect {
        ch = (sw / target_aspect).round();
        sy = ((sh - ch) / 2.0).round();
    }
    resample(
        src,
        sx as usize,
        sy as usize,
        cw as usize,
        ch as usize,
        tw as usize,
        th as usize,
    )
}

/// Resamples a rectangle of `src` to `tw x th`.
fn resample(
    src: &RgbaImage,
    cx: usize,
    cy: usize,
    cw: usize,
    ch: usize,
    tw: usize,
    th: usize,
) -> RgbaImage {
    let mut out = RgbaImage::new(tw as u32, th as u32);
    if cw == 0 || ch == 0 || tw == 0 || th == 0 {
        return out;
    }
    let stride = src.width as usize;
    let (kx, ky) = (cw as f32 / tw as f32, ch as f32 / th as f32);
    for y in 0..th {
        for x in 0..tw {
            let acc = if kx > 1.0 || ky > 1.0 {
                // Area average over the source footprint.
                let (x0, x1) = (cx as f32 + x as f32 * kx, cx as f32 + (x + 1) as f32 * kx);
                let (y0, y1) = (cy as f32 + y as f32 * ky, cy as f32 + (y + 1) as f32 * ky);
                let mut sum = [0.0f32; 4];
                let mut wsum = 0.0;
                for sy in (y0.floor() as usize)..(y1.ceil() as usize).min(cy + ch) {
                    let wy = (y1.min(sy as f32 + 1.0) - y0.max(sy as f32)).max(0.0);
                    for sx in (x0.floor() as usize)..(x1.ceil() as usize).min(cx + cw) {
                        let wx = (x1.min(sx as f32 + 1.0) - x0.max(sx as f32)).max(0.0);
                        let wgt = wx * wy;
                        let i = (sy * stride + sx) * 4;
                        let a = f32::from(src.pixels[i + 3]);
                        for k in 0..3 {
                            sum[k] += f32::from(src.pixels[i + k]) * a * wgt;
                        }
                        sum[3] += a * wgt;
                        wsum += wgt;
                    }
                }
                let a = if wsum > 0.0 { sum[3] / wsum } else { 0.0 };
                let un = |k: usize| if sum[3] > 0.0 { sum[k] / sum[3] } else { 0.0 };
                [un(0), un(1), un(2), a]
            } else {
                let sxf = (cx as f32 + (x as f32 + 0.5) * kx - 0.5)
                    .clamp(cx as f32, (cx + cw - 1) as f32);
                let syf = (cy as f32 + (y as f32 + 0.5) * ky - 0.5)
                    .clamp(cy as f32, (cy + ch - 1) as f32);
                let (x0, y0) = (sxf.floor() as usize, syf.floor() as usize);
                let (x1, y1) = ((x0 + 1).min(cx + cw - 1), (y0 + 1).min(cy + ch - 1));
                let (fx, fy) = (sxf - x0 as f32, syf - y0 as f32);
                let mut c = [0.0f32; 4];
                for (k, o) in c.iter_mut().enumerate() {
                    let p =
                        |xx: usize, yy: usize| f32::from(src.pixels[(yy * stride + xx) * 4 + k]);
                    *o = (p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx) * (1.0 - fy)
                        + (p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx) * fy;
                }
                c
            };
            let i = (y * tw + x) * 4;
            for k in 0..4 {
                out.pixels[i + k] = q(acc[k]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: u32, h: u32, rgb: [u8; 3]) -> RgbaImage {
        let mut img = RgbaImage::new(w, h);
        for p in img.pixels.chunks_exact_mut(4) {
            p.copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
        img
    }

    fn left_half_person() -> Vec<f32> {
        (0..MASK_SIDE * MASK_SIDE)
            .map(|i| {
                if i % MASK_SIDE < MASK_SIDE / 2 {
                    1.0
                } else {
                    0.0
                }
            })
            .collect()
    }

    #[test]
    fn conference_92_no_mask_leaves_the_frame_alone() {
        let mut f = flat(64, 36, [10, 20, 30]);
        let before = f.clone();
        composite_filter(&mut f, None, &BgFilter::Blur, None);
        assert_eq!(f, before);
        composite_filter(&mut f, Some(&left_half_person()), &BgFilter::None, None);
        assert_eq!(f, before);
        composite_filter(&mut f, Some(&[0.0; 10]), &BgFilter::Blur, None);
        assert_eq!(f, before, "a mask of the wrong size is ignored");
        composite_filter(&mut f, Some(&left_half_person()), &BgFilter::Blue, None);
        assert_eq!(f, before, "an image filter without an image is none");
    }

    #[test]
    fn conference_90_image_background_replaces_everything_but_the_person() {
        let mut f = flat(128, 72, [200, 0, 0]);
        let bg = flat(128, 72, [0, 0, 200]);
        composite_filter(
            &mut f,
            Some(&left_half_person()),
            &BgFilter::Blue,
            Some(&bg),
        );
        assert_eq!(
            f.get(10, 36),
            [200, 0, 0, 255],
            "inside the person: the frame"
        );
        assert_eq!(f.get(118, 36), [0, 0, 200, 255], "outside: the background");
        let edge = f.get(64, 36);
        assert!(edge[0] > 0 && edge[0] < 200, "the edge is soft: {edge:?}");
    }

    #[test]
    fn conference_90_blur_keeps_the_person_sharp_and_blurs_the_rest() {
        let (w, h) = (128u32, 72u32);
        let mut f = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let v = if (x / 2 + y / 2) % 2 == 0 { 255 } else { 0 };
                let i = ((y * w + x) * 4) as usize;
                f.pixels[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let before = f.clone();
        composite_filter(&mut f, Some(&left_half_person()), &BgFilter::Blur, None);
        assert_eq!(f.get(10, 30), before.get(10, 30), "the person is untouched");
        let blurred = f.get(110, 30)[0];
        assert!(
            (60..200).contains(&blurred),
            "a checkerboard blurs to grey: {blurred}"
        );
    }

    #[test]
    fn cover_fit_crops_to_the_target_aspect() {
        // 200x100 into 100x100: the centre 100x100.
        let mut src = RgbaImage::new(200, 100);
        for y in 0..100u32 {
            for x in 0..200u32 {
                let i = ((y * 200 + x) * 4) as usize;
                src.pixels[i..i + 4].copy_from_slice(&[
                    if x < 50 { 255 } else { 0 },
                    0,
                    if x >= 150 { 255 } else { 0 },
                    255,
                ]);
            }
        }
        let out = cover_fit(&src, 100, 100);
        assert_eq!((out.width, out.height), (100, 100));
        assert_eq!(
            out.get(0, 50),
            [0, 0, 0, 255],
            "the red left edge was cropped"
        );
        assert_eq!(out.get(99, 50), [0, 0, 0, 255], "and the blue right edge");
    }
}
