//! One still picture from bytes: what `createImageBitmap(new Blob([bytes]))` yields in the web
//! client, i.e. the first frame, upright (EXIF orientation applied), as straight RGBA.

use std::io::Cursor;

use image::ImageDecoder;

use crate::png::{DecodeOpts, MAX_PIXELS, MAX_SIDE, decode_png};
use crate::{MediaError, RgbaImage};

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Decodes PNG (own path, colour chunks honoured), JPEG, WebP, BMP and ICO. Anything else, and
/// anything undecodable, is [`MediaError::Unsupported`], the dialog's "not a picture" message.
pub fn decode_still(bytes: &[u8]) -> Result<RgbaImage, MediaError> {
    if bytes.len() >= 8 && bytes[..8] == PNG_SIGNATURE {
        return decode_png(bytes, DecodeOpts::default()).map_err(|_| MediaError::Unsupported);
    }
    decode_other(bytes).ok_or(MediaError::Unsupported)
}

fn decode_other(bytes: &[u8]) -> Option<RgbaImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_PIXELS * 4 * 2);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w as u64 * h as u64 > MAX_PIXELS {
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
