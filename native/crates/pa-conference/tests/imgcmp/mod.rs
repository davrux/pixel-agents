//! Image comparison for the compositor and background oracles: PNG fixtures in, SSIM out.
#![allow(dead_code, clippy::chunks_exact_to_as_chunks)]

use pa_media::RgbaImage;
use pa_media::png::{DecodeOpts, decode_png};

pub fn load(path: &str) -> RgbaImage {
    let bytes = std::fs::read(path)
        .unwrap_or_else(|e| panic!("{path}: {e} (run tools/fixtures.sh composite)"));
    decode_png(&bytes, DecodeOpts::default()).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn luma(img: &RgbaImage) -> Vec<f64> {
    img.pixels
        .chunks_exact(4)
        .map(|p| 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]))
        .collect()
}

/// Mean SSIM over the luma of two images of equal size: 8x8 windows on a stride of 4 with
/// uniform weights and the usual constants (K1 0.01, K2 0.03, L 255).
pub fn ssim(a: &RgbaImage, b: &RgbaImage) -> f64 {
    assert_eq!((a.width, a.height), (b.width, b.height), "sizes differ");
    let (w, h) = (a.width as usize, a.height as usize);
    let (la, lb) = (luma(a), luma(b));
    let (c1, c2) = ((0.01f64 * 255.0).powi(2), (0.03f64 * 255.0).powi(2));
    let (mut total, mut n) = (0.0, 0usize);
    let mut y = 0;
    while y + 8 <= h {
        let mut x = 0;
        while x + 8 <= w {
            let (mut sa, mut sb, mut saa, mut sbb, mut sab) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for j in 0..8 {
                for i in 0..8 {
                    let (p, q) = (la[(y + j) * w + x + i], lb[(y + j) * w + x + i]);
                    sa += p;
                    sb += q;
                    saa += p * p;
                    sbb += q * q;
                    sab += p * q;
                }
            }
            let m = 64.0;
            let (ma, mb) = (sa / m, sb / m);
            let (va, vb, cov) = (saa / m - ma * ma, sbb / m - mb * mb, sab / m - ma * mb);
            total += ((2.0 * ma * mb + c1) * (2.0 * cov + c2))
                / ((ma * ma + mb * mb + c1) * (va + vb + c2));
            n += 1;
            x += 4;
        }
        y += 4;
    }
    total / n as f64
}

/// Mean and largest absolute channel difference (RGB).
pub fn diff(a: &RgbaImage, b: &RgbaImage) -> (f64, u8) {
    assert_eq!(a.pixels.len(), b.pixels.len());
    let (mut sum, mut max, mut n) = (0u64, 0u8, 0u64);
    for (p, q) in a.pixels.chunks_exact(4).zip(b.pixels.chunks_exact(4)) {
        for k in 0..3 {
            let d = p[k].abs_diff(q[k]);
            sum += u64::from(d);
            max = max.max(d);
            n += 1;
        }
    }
    (sum as f64 / n as f64, max)
}
