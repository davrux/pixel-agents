//! Pictures for the timeline and avatars: the first frame of any format a browser opens, upright,
//! as straight RGBA, ready for a Bevy `Image` or an egui texture.
//!
//! Copied from `native/crates/pa-media/src/lib.rs` (`RgbaImage`, `decode_picture`) and
//! `still.rs`, with one simplification: every format goes through the `image` crate, PNG and GIF
//! included. pa-media's own PNG path applied iCCP profiles the way `createImageBitmap` does, and
//! its own GIF decoder matched the TypeScript's error texts; neither matters for a chat picture,
//! so both stayed behind (with the `moxcms` and GIF decoder dependencies).

use std::io::Cursor;

use image::ImageDecoder as _;

/// The largest side a picture may have.
pub const MAX_SIDE: u32 = 16384;
/// The most pixels a picture may have.
pub const MAX_PIXELS: u64 = 64 * 1024 * 1024;

/// Straight (non-premultiplied) RGBA8 image.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RgbaImage {
    /// Width px.
    pub width: u32,
    /// Height px.
    pub height: u32,
    /// `width * height * 4` bytes, row-major.
    pub pixels: Vec<u8>,
}

/// The first frame of a picture (PNG, JPEG, WebP, BMP, ICO, GIF), upright (EXIF orientation
/// applied), as straight RGBA. `None` for anything else or anything undecodable.
pub fn decode_picture(bytes: &[u8]) -> Option<RgbaImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_PIXELS * 4 * 2);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    img.apply_orientation(orientation);
    let rgba = img.into_rgba8();
    Some(RgbaImage {
        width: rgba.width(),
        height: rgba.height(),
        pixels: rgba.into_raw(),
    })
}
