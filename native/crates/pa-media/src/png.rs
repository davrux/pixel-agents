//! PNG in and out (render.md 8.4 item 1, acceptance item 4).
//!
//! Decoding reproduces what `createImageBitmap` gives the web client, as measured in headless
//! Chromium 156 (`crates/pa-media/tools/oracle-png.mts`, results in `tests/fixtures/png_oracle.json`):
//!
//! * 16-bit samples keep their HIGH byte (`0x0180` is 1, `0x80ff` is 128), not a rounded scale;
//! * palette, tRNS and low bit depths expand exactly (a 1-bit gray is 0 or 255, 2-bit is a
//!   multiple of 85);
//! * colour chunks follow Skia's precedence: `iCCP` profile, else `sRGB` (untouched), else
//!   `cHRM` + `gAMA` (a pure-gamma space with those primaries), else `gAMA` alone (sRGB primaries
//!   with that gamma, left untouched when the value is in 43182..=47727, a window measured against
//!   Chromium); `cHRM` without `gAMA` is ignored. The result is converted to sRGB;
//! * the premultiplied round trip a 2D canvas applies (`premultiply_quantise`) is
//!   [`quantise_premultiplied`], verified against every one of the 65 536 (colour, alpha) pairs.
//!
//! No bundled or served art carries a colour chunk (`fixtures/art/manifest.json`), so for the
//! game's own sheets none of the colour handling runs.

use std::io::Cursor;

use crate::color::{self, Source};
use crate::{MediaError, RgbaImage};

/// Widest or tallest PNG [`decode_png`] accepts.
pub const MAX_SIDE: u32 = 16384;
/// Most pixels [`decode_png`] accepts (64 Mpx is 256 MiB of RGBA).
pub const MAX_PIXELS: u64 = 64 * 1024 * 1024;

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Decoder options settled by the oracle (render.md 8.4, acceptance item 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DecodeOpts {
    /// Reproduce Chromium's 8-bit premultiply/unpremultiply round trip on semi-transparent
    /// pixels (what a pixel read back from a 2D canvas looks like). Off by default: the GPU
    /// path premultiplies in the shader and the loss is under half a level per channel there.
    pub premultiply_quantise: bool,
}

/// Decodes a PNG to straight RGBA8 (gAMA/cHRM/iCCP/sRGB handled as `createImageBitmap` does).
pub fn decode_png(bytes: &[u8], opts: DecodeOpts) -> Result<RgbaImage, MediaError> {
    if bytes.len() < 8 || bytes[..8] != SIGNATURE {
        return Err(MediaError::Unsupported);
    }
    let limits = png::Limits { bytes: 1 << 29 };
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), limits);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|e| MediaError::Decode(e.to_string()))?;
    let (width, height) = {
        let i = reader.info();
        (i.width, i.height)
    };
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(MediaError::Decode(format!("PNG is {width}x{height}")));
    }
    if width as u64 * height as u64 > MAX_PIXELS {
        return Err(MediaError::Decode(format!(
            "PNG is {width}x{height}, over {MAX_PIXELS} pixels"
        )));
    }
    let source = color_source(reader.info());

    let size = reader
        .output_buffer_size()
        .ok_or_else(|| MediaError::Decode("PNG output size overflows".into()))?;
    let mut buf = vec![0u8; size];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|e| MediaError::Decode(e.to_string()))?;
    let (ct, depth) = reader.output_color_type();
    if depth != png::BitDepth::Eight {
        return Err(MediaError::Decode("PNG did not decode to 8 bits".into()));
    }
    let n = width as usize * height as usize;
    // A decoded RGBA image already IS the pixel buffer: reuse it rather than holding a second copy
    // (a 64 Mpx picture is 256 MiB, twice that at the peak otherwise).
    let mut pixels = if ct == png::ColorType::Rgba {
        if frame.buffer_size() < n * 4 {
            return Err(MediaError::Decode("PNG data is short".into()));
        }
        buf.truncate(n * 4);
        buf
    } else {
        let data = &buf[..frame.buffer_size()];
        let mut pixels = vec![0u8; n * 4];
        match ct {
            png::ColorType::Rgb => {
                for (d, s) in pixels.chunks_exact_mut(4).zip(data.chunks_exact(3)) {
                    d[..3].copy_from_slice(s);
                    d[3] = 255;
                }
            }
            png::ColorType::Grayscale => {
                for (d, &g) in pixels.chunks_exact_mut(4).zip(data) {
                    d.copy_from_slice(&[g, g, g, 255]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                for (d, s) in pixels.chunks_exact_mut(4).zip(data.chunks_exact(2)) {
                    d.copy_from_slice(&[s[0], s[0], s[0], s[1]]);
                }
            }
            png::ColorType::Rgba => unreachable!("handled above"),
            png::ColorType::Indexed => {
                return Err(MediaError::Decode("PNG palette was not expanded".into()));
            }
        }
        pixels
    };
    color::to_srgb(&mut pixels, &source);
    if opts.premultiply_quantise {
        quantise_premultiplied(&mut pixels);
    }
    Ok(RgbaImage {
        width,
        height,
        pixels,
    })
}

fn color_source(info: &png::Info<'_>) -> Source {
    if let Some(icc) = &info.icc_profile {
        return Source::Icc(icc.to_vec());
    }
    if info.srgb.is_some() {
        return Source::None;
    }
    match (info.gama_chunk, info.chrm_chunk) {
        (Some(g), Some(c)) => Source::GammaChrm {
            gamma: g.into_value() as f64,
            chrm: [
                c.white.0.into_value() as f64,
                c.white.1.into_value() as f64,
                c.red.0.into_value() as f64,
                c.red.1.into_value() as f64,
                c.green.0.into_value() as f64,
                c.green.1.into_value() as f64,
                c.blue.0.into_value() as f64,
                c.blue.1.into_value() as f64,
            ],
        },
        (Some(g), None) => Source::Gamma(g.into_value() as f64),
        _ => Source::None,
    }
}

/// The 8-bit premultiplied round trip of a 2D canvas, applied in place to straight RGBA:
/// every colour channel becomes `unpremultiply(premultiply(c, a), a)`; alpha 0 pixels become
/// transparent black.
///
/// Premultiply is `(c*a + 127) / 255` in integers; unpremultiply is Skia's raster-pipeline float
/// path, `rint(((p * s) * (1 / (a * s))) * 255)` with `s = 1/255` in single precision. Both were
/// fitted to the browser's 65 536 (colour, alpha) results with no mismatch
/// (`png_oracle.rs::premultiply_round_trip_is_exact_for_all_65536_pairs`); integer-only
/// formulas (round, floor, Skia's 24-bit table) miss between 450 and 30 000 of them.
pub fn quantise_premultiplied(rgba: &mut [u8]) {
    let s: f32 = 1.0 / 255.0;
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a == 255 {
            continue;
        }
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
            continue;
        }
        let inv = 1.0f32 / (a as f32 * s);
        for c in &mut px[..3] {
            let p = (*c as u32 * a + 127) / 255;
            let u = ((p as f32 * s) * inv * 255.0).round_ties_even();
            *c = u.clamp(0.0, 255.0) as u8;
        }
    }
}

/// Encodes straight RGBA8 to an 8-bit RGBA non-interlaced PNG. Settings follow the server's own
/// writer for pixel art: no scanline filter (`filterType: 0`), default deflate strategy.
pub fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, MediaError> {
    let expect = img.width as usize * img.height as usize * 4;
    if img.width == 0 || img.height == 0 || img.pixels.len() != expect {
        return Err(MediaError::Encode(format!(
            "bad image: {}x{} with {} bytes",
            img.width,
            img.height,
            img.pixels.len()
        )));
    }
    let mut out = Vec::with_capacity(expect / 4 + 1024);
    {
        let mut enc = png::Encoder::new(&mut out, img.width, img.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_filter(png::Filter::NoFilter);
        enc.set_compression(png::Compression::Balanced);
        let mut w = enc
            .write_header()
            .map_err(|e| MediaError::Encode(e.to_string()))?;
        w.write_image_data(&img.pixels)
            .map_err(|e| MediaError::Encode(e.to_string()))?;
        w.finish().map_err(|e| MediaError::Encode(e.to_string()))?;
    }
    Ok(out)
}
