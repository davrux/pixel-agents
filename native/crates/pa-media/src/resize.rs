//! Area-average downscale on premultiplied alpha: what the television packer needs in place of
//! the browser's "high quality" smoothing (the server accepts any resampling filter, and a box
//! filter on premultiplied colour has no dark fringe at transparent edges).

use crate::RgbaImage;

/// Weights of source samples `[i0, i1)` for destination index `d` of `dd` over `sd` samples.
fn span(d: u32, dd: u32, sd: u32) -> (usize, Vec<f32>) {
    let s = sd as f64 / dd as f64;
    let start = d as f64 * s;
    let end = ((d + 1) as f64 * s).min(sd as f64);
    let i0 = start.floor() as usize;
    let i1 = (end.ceil() as usize).clamp(i0 + 1, sd as usize);
    let total = (end - start).max(f64::MIN_POSITIVE);
    let w = (i0..i1)
        .map(|i| {
            let lo = start.max(i as f64);
            let hi = end.min(i as f64 + 1.0);
            ((hi - lo).max(0.0) / total) as f32
        })
        .collect();
    (i0, w)
}

/// Scales `src` to `dw` x `dh`. Equal size returns a copy.
pub(crate) fn scale_to(src: &RgbaImage, dw: u32, dh: u32) -> RgbaImage {
    scale_pixels(&src.pixels, src.width, src.height, dw, dh)
}

/// [`scale_to`] over a borrowed pixel buffer, so a caller that holds a canvas does not copy it.
pub(crate) fn scale_pixels(pixels: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> RgbaImage {
    if sw == dw && sh == dh {
        return RgbaImage {
            width: sw,
            height: sh,
            pixels: pixels.to_vec(),
        };
    }
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return RgbaImage::new(dw, dh);
    }
    // Premultiplied, 0..255 domain: [c*a/255 x3, a].
    let hx: Vec<(usize, Vec<f32>)> = (0..dw).map(|x| span(x, dw, sw)).collect();
    let mut mid = vec![0f32; dw as usize * sh as usize * 4];
    for y in 0..sh as usize {
        let row = &pixels[y * sw as usize * 4..(y + 1) * sw as usize * 4];
        for (x, (i0, w)) in hx.iter().enumerate() {
            let mut acc = [0f32; 4];
            for (k, wk) in w.iter().enumerate() {
                let p = &row[(i0 + k) * 4..(i0 + k) * 4 + 4];
                let a = p[3] as f32;
                acc[0] += wk * p[0] as f32 * a / 255.0;
                acc[1] += wk * p[1] as f32 * a / 255.0;
                acc[2] += wk * p[2] as f32 * a / 255.0;
                acc[3] += wk * a;
            }
            let o = (y * dw as usize + x) * 4;
            mid[o..o + 4].copy_from_slice(&acc);
        }
    }
    let mut out = RgbaImage::new(dw, dh);
    for y in 0..dh {
        let (j0, w) = span(y, dh, sh);
        for x in 0..dw as usize {
            let mut acc = [0f32; 4];
            for (k, wk) in w.iter().enumerate() {
                let o = ((j0 + k) * dw as usize + x) * 4;
                for c in 0..4 {
                    acc[c] += wk * mid[o + c];
                }
            }
            let o = (y as usize * dw as usize + x) * 4;
            let a = acc[3];
            if a > 0.0 {
                for c in 0..3 {
                    out.pixels[o + c] = (acc[c] * 255.0 / a + 0.5).clamp(0.0, 255.0) as u8;
                }
                out.pixels[o + 3] = (a + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}
