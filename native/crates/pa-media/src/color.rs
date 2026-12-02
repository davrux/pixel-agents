//! Conversion of a PNG's declared colour space to sRGB, following Skia's `read_color_profile`
//! as Chromium applies it (see `png.rs` for the measured rules). Straight RGBA8 in, straight
//! RGBA8 out, alpha untouched.

use moxcms::{ColorProfile, Layout, TransformOptions};

/// What a PNG says about its colours.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Source {
    /// Nothing, or an `sRGB` chunk: the samples are sRGB already.
    None,
    /// `gAMA` alone (the stored value / 100000), sRGB primaries assumed.
    Gamma(f64),
    /// `gAMA` and `cHRM`: white x y, red x y, green x y, blue x y.
    GammaChrm { gamma: f64, chrm: [f64; 8] },
    /// An embedded ICC profile.
    Icc(Vec<u8>),
}

/// `gAMA` values (x 100000) Chromium treats as "close enough to sRGB" and leaves alone when no
/// `cHRM` is present. Measured: 43181 changes pixels, 43182..=47727 does not, 47728 changes.
const GAMMA_NOOP: std::ops::RangeInclusive<f64> = 0.43182..=0.47727;

pub(crate) fn to_srgb(rgba: &mut [u8], src: &Source) {
    match src {
        Source::None => {}
        Source::Gamma(g) => {
            // The stored value is rounded to 5 decimals by the file, so compare with half a unit
            // of slack on both ends.
            let g = *g;
            if g <= 0.0 || (g + 5e-6 >= *GAMMA_NOOP.start() && g - 5e-6 <= *GAMMA_NOOP.end()) {
                return;
            }
            let lut = gamma_lut(g);
            for px in rgba.chunks_exact_mut(4) {
                for c in &mut px[..3] {
                    *c = lut[*c as usize];
                }
            }
        }
        Source::GammaChrm { gamma, chrm } => {
            if *gamma <= 0.0 {
                return;
            }
            let Some(m_src) = primaries_to_xyz_d50(chrm) else {
                return;
            };
            let m_dst = primaries_to_xyz_d50(&SRGB_CHRM).expect("sRGB primaries are valid");
            let Some(m_dst_inv) = invert(&m_dst) else {
                return;
            };
            let m = mul(&m_dst_inv, &m_src);
            let exp = 1.0 / gamma;
            let dec: Vec<f64> = (0..256).map(|v| (v as f64 / 255.0).powf(exp)).collect();
            for px in rgba.chunks_exact_mut(4) {
                let (r, g, b) = (
                    dec[px[0] as usize],
                    dec[px[1] as usize],
                    dec[px[2] as usize],
                );
                for (k, out) in px[..3].iter_mut().enumerate() {
                    let lin = m[k][0] * r + m[k][1] * g + m[k][2] * b;
                    *out = encode_srgb_u8(lin);
                }
            }
        }
        Source::Icc(profile) => icc_to_srgb(rgba, profile),
    }
}

fn gamma_lut(g: f64) -> [u8; 256] {
    let exp = 1.0 / g;
    let mut lut = [0u8; 256];
    for (v, o) in lut.iter_mut().enumerate() {
        *o = encode_srgb_u8((v as f64 / 255.0).powf(exp));
    }
    lut
}

fn encode_srgb_u8(lin: f64) -> u8 {
    let l = lin.clamp(0.0, 1.0);
    let e = if l <= 0.003_130_8 {
        12.92 * l
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (e * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8
}

fn icc_to_srgb(rgba: &mut [u8], profile: &[u8]) {
    let Ok(src) = ColorProfile::new_from_slice(profile) else {
        return;
    };
    let dst = ColorProfile::new_srgb();
    let Ok(t) = src.create_transform_8bit(
        Layout::Rgba,
        &dst,
        Layout::Rgba,
        TransformOptions::default(),
    ) else {
        return;
    };
    let mut out = vec![0u8; rgba.len()];
    if t.transform(rgba, &mut out).is_ok() {
        for (d, o) in rgba.chunks_exact_mut(4).zip(out.chunks_exact(4)) {
            d[..3].copy_from_slice(&o[..3]);
        }
    }
}

type M3 = [[f64; 3]; 3];

const SRGB_CHRM: [f64; 8] = [0.3127, 0.3290, 0.64, 0.33, 0.30, 0.60, 0.15, 0.06];
const D50: [f64; 3] = [0.964_202_88, 1.0, 0.824_905_40];
const BRADFORD: M3 = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];

fn mul(a: &M3, b: &M3) -> M3 {
    let mut o = [[0.0; 3]; 3];
    for (i, row) in o.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

fn mul_v(m: &M3, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| (0..3).map(|k| m[i][k] * v[k]).sum())
}

fn invert(m: &M3) -> Option<M3> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let d = 1.0 / det;
    Some([
        [
            (m[1][1] * m[2][2] - m[1][2] * m[2][1]) * d,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * d,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * d,
        ],
        [
            (m[1][2] * m[2][0] - m[1][0] * m[2][2]) * d,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * d,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * d,
        ],
        [
            (m[1][0] * m[2][1] - m[1][1] * m[2][0]) * d,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * d,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * d,
        ],
    ])
}

fn xy_to_xyz(x: f64, y: f64) -> [f64; 3] {
    [x / y, 1.0, (1.0 - x - y) / y]
}

/// `skcms_PrimariesToXYZD50`: the matrix from linear RGB with the given primaries and white to
/// XYZ adapted (Bradford) to D50.
fn primaries_to_xyz_d50(c: &[f64; 8]) -> Option<M3> {
    if c.iter().any(|v| !v.is_finite()) || c[1] <= 0.0 || c[3] <= 0.0 || c[5] <= 0.0 || c[7] <= 0.0
    {
        return None;
    }
    let white = xy_to_xyz(c[0], c[1]);
    let r = xy_to_xyz(c[2], c[3]);
    let g = xy_to_xyz(c[4], c[5]);
    let b = xy_to_xyz(c[6], c[7]);
    let prim: M3 = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let s = mul_v(&invert(&prim)?, white);
    let to_xyz: M3 = [
        [prim[0][0] * s[0], prim[0][1] * s[1], prim[0][2] * s[2]],
        [prim[1][0] * s[0], prim[1][1] * s[1], prim[1][2] * s[2]],
        [prim[2][0] * s[0], prim[2][1] * s[1], prim[2][2] * s[2]],
    ];
    // Bradford adaptation white -> D50.
    let wc = mul_v(&BRADFORD, white);
    let dc = mul_v(&BRADFORD, D50);
    if wc.iter().any(|v| v.abs() < 1e-12) {
        return None;
    }
    let scale: M3 = [
        [dc[0] / wc[0], 0.0, 0.0],
        [0.0, dc[1] / wc[1], 0.0],
        [0.0, 0.0, dc[2] / wc[2]],
    ];
    let adapt = mul(&invert(&BRADFORD)?, &mul(&scale, &BRADFORD));
    Some(mul(&adapt, &to_xyz))
}
