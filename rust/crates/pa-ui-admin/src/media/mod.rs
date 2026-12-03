//! Image bytes in and out: PNG decode and encode, the `gifDecode.ts` port, stills a browser opens
//! (JPEG, WebP, BMP, ICO), the area-average downscale and the television packer. Pure functions of
//! bytes; the callers run the heavy ones off the UI thread.

pub mod gif;
pub mod resize;
pub mod tv;

use std::io::Cursor;

/// Widest or tallest picture decoded.
pub const MAX_SIDE: u32 = 16384;
/// Most pixels decoded (64 Mpx is 256 MiB of RGBA).
pub const MAX_PIXELS: u64 = 64 * 1024 * 1024;

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Straight (non-premultiplied) RGBA8.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4`, row-major.
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    /// A transparent image.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width as usize * height as usize * 4],
        }
    }

    /// The pixel at `(x, y)`; transparent outside.
    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0; 4];
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ]
    }
}

/// Errors of the image paths. The first two read as the television dialog's own sentences.
#[derive(Debug)]
pub enum MediaError {
    TooLarge,
    Unsupported,
    Gif(gif::GifError),
    Decode(String),
    Encode(String),
}

impl std::fmt::Display for MediaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MediaError::TooLarge => f.write_str("That file is too big (50 MB at most)."),
            MediaError::Unsupported => f.write_str("That file is not a picture this browser can open."),
            MediaError::Gif(e) => write!(f, "{e}"),
            MediaError::Decode(m) => write!(f, "decode failed: {m}"),
            MediaError::Encode(m) => f.write_str(m),
        }
    }
}

impl From<gif::GifError> for MediaError {
    fn from(e: gif::GifError) -> Self {
        MediaError::Gif(e)
    }
}

/// Decodes a PNG to straight RGBA8 (any colour type and depth; 16-bit keeps its high byte, as a
/// browser does). Colour chunks are not applied: no game art carries one.
pub fn decode_png(bytes: &[u8]) -> Result<RgbaImage, MediaError> {
    if bytes.len() < 8 || bytes[..8] != PNG_SIGNATURE {
        return Err(MediaError::Unsupported);
    }
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), png::Limits { bytes: 1 << 29 });
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| MediaError::Decode(e.to_string()))?;
    let (width, height) = (reader.info().width, reader.info().height);
    if width == 0
        || height == 0
        || width > MAX_SIDE
        || height > MAX_SIDE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(MediaError::Decode(format!("PNG is {width}x{height}")));
    }
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| MediaError::Decode("PNG too large".into()))?;
    let mut buf = vec![0u8; size];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|e| MediaError::Decode(e.to_string()))?;
    let data = &buf[..frame.buffer_size()];
    let n = width as usize * height as usize;
    let mut pixels = vec![0u8; n * 4];
    match frame.color_type {
        png::ColorType::Rgba => pixels.copy_from_slice(&data[..n * 4]),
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
        png::ColorType::Indexed => return Err(MediaError::Decode("palette not expanded".into())),
    }
    Ok(RgbaImage { width, height, pixels })
}

/// Encodes straight RGBA8 as an 8-bit RGBA non-interlaced PNG, with no scanline filter — the
/// settings the server's own writer uses for pixel art.
pub fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, MediaError> {
    let expect = img.width as usize * img.height as usize * 4;
    if img.width == 0 || img.height == 0 || img.pixels.len() != expect {
        return Err(MediaError::Encode(format!("bad image: {}x{}", img.width, img.height)));
    }
    let mut out = Vec::with_capacity(expect / 4 + 1024);
    {
        let mut enc = png::Encoder::new(&mut out, img.width, img.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_filter(png::Filter::NoFilter);
        enc.set_compression(png::Compression::Balanced);
        let mut w = enc.write_header().map_err(|e| MediaError::Encode(e.to_string()))?;
        w.write_image_data(&img.pixels)
            .map_err(|e| MediaError::Encode(e.to_string()))?;
        w.finish().map_err(|e| MediaError::Encode(e.to_string()))?;
    }
    Ok(out)
}

/// The first frame of any picture a browser opens (`createImageBitmap`): PNG, JPEG, WebP, BMP, ICO
/// and GIF, upright (EXIF orientation applied), straight RGBA.
pub fn decode_picture(bytes: &[u8]) -> Result<RgbaImage, MediaError> {
    if gif::is_gif(bytes) {
        let parsed = gif::parse_gif(bytes)?;
        let mut first = None;
        gif::render_gif(&parsed, bytes, |i| i == 0, |_, rgba| first = Some(rgba.to_vec()));
        return first
            .map(|pixels| RgbaImage {
                width: parsed.width,
                height: parsed.height,
                pixels,
            })
            .ok_or(MediaError::Unsupported);
    }
    decode_still(bytes)
}

/// A still (anything but a GIF); anything undecodable is [`MediaError::Unsupported`].
pub fn decode_still(bytes: &[u8]) -> Result<RgbaImage, MediaError> {
    if bytes.len() >= 8 && bytes[..8] == PNG_SIGNATURE {
        return decode_png(bytes).map_err(|_| MediaError::Unsupported);
    }
    decode_other(bytes).ok_or(MediaError::Unsupported)
}

fn decode_other(bytes: &[u8]) -> Option<RgbaImage> {
    use image::ImageDecoder;
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_PIXELS * 8);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_round_trip() {
        let mut img = RgbaImage::new(3, 2);
        img.pixels[0..4].copy_from_slice(&[1, 2, 3, 255]);
        img.pixels[20..24].copy_from_slice(&[9, 8, 7, 128]);
        let back = decode_png(&encode_png(&img).unwrap()).unwrap();
        assert_eq!(back, img);
    }
}
