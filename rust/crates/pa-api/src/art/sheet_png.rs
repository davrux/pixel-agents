//! The gate for the one untrusted IMAGE this server decodes — a port of `server/src/art/sheetPng.ts`.
//!
//! The order is what makes it safe: a byte cap, the PNG signature, an 8-bit non-interlaced IHDR,
//! and the DECLARED dimensions checked against the frame size and the cell budget — all before a
//! decoder sees the file, so a 73-byte bomb claiming 30000×30000 never reaches one. The picture is
//! then re-encoded rather than stored as it arrived, so what other viewers are served is a PNG this
//! server wrote. Decoding and encoding are synchronous here; callers run them on the blocking pool
//! (the TypeScript moved zlib off the tick thread for the same reason).

/// Derived: the largest legal sheet is 1.50 MB even as incompressible noise.
pub const MAX_SHEET_PNG_BYTES: usize = 2 * 1024 * 1024;
/// A television picture (a grid of up to 48 frames of 128×96) — `MAX_TV_PNG_BYTES`.
pub const MAX_TV_PNG_BYTES: usize = 3 * 1024 * 1024;
/// `MAX_CHAR_DIM` (`characterSpec.ts`).
pub const MAX_CHAR_DIM: u32 = 64;
/// `MAX_TRACK_FRAMES`.
pub const MAX_TRACK_FRAMES: u32 = 64;
/// `MAX_SHEET_CELLS` = 4 × 24 × 64 × 64.
pub const MAX_SHEET_CELLS: u64 = 4 * 24 * 64 * 64;
/// `CHARACTER_DIRECTIONS`: the row order of every character and pet sheet.
pub const DIRECTIONS: [&str; 4] = ["down", "up", "right", "left"];

const SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PngHeader {
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    pub colour_type: u8,
    pub interlace: u8,
}

/// `readPngHeader`: the signature and the IHDR, read without decoding anything.
pub fn read_png_header(b: &[u8]) -> Option<PngHeader> {
    if b.len() < 33 || b[..8] != SIGNATURE || &b[12..16] != b"IHDR" {
        return None;
    }
    let be = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    Some(PngHeader {
        width: be(16),
        height: be(20),
        bit_depth: b[24],
        colour_type: b[25],
        interlace: b[28],
    })
}

/// A sheet that passed: re-encoded by this server, with the geometry read from the header.
#[derive(Debug)]
pub struct Sheet {
    pub png: Vec<u8>,
    /// Frames per direction row, from the width.
    pub frames: u32,
    /// The direction rows the image actually has, in order.
    pub dirs: Vec<&'static str>,
}

/// `sheetFromPng`.
pub fn sheet_from_png(bytes: &[u8], frame_w: i64, frame_h: i64) -> Result<Sheet, String> {
    if bytes.len() > MAX_SHEET_PNG_BYTES {
        return Err(format!("over {MAX_SHEET_PNG_BYTES} bytes"));
    }
    let head = read_png_header(bytes).ok_or("not a PNG")?;
    // 8 bits per channel and no interlacing: what a browser canvas produces, and the narrowest
    // decoder path. 16-bit doubles the memory a decode needs for the same picture.
    if head.bit_depth != 8 {
        return Err(format!("bit depth {}", head.bit_depth));
    }
    if head.interlace != 0 {
        return Err("interlaced".into());
    }
    let (w, h) = (head.width as u64, head.height as u64);
    if w < 1 || h < 1 {
        return Err("empty".into());
    }
    if w * h > MAX_SHEET_CELLS {
        return Err(format!("{w}×{h} is over {MAX_SHEET_CELLS} pixels"));
    }
    let dim = 1..=MAX_CHAR_DIM as i64;
    if !dim.contains(&frame_w) || !dim.contains(&frame_h) {
        return Err(format!("frame {frame_w}×{frame_h}"));
    }
    let (fw, fh) = (frame_w as u64, frame_h as u64);
    if w % fw != 0 || h % fh != 0 {
        return Err(format!("{w}×{h} is not a whole number of {fw}×{fh} cells"));
    }
    let frames = (w / fw) as u32;
    let rows = (h / fh) as usize;
    if frames > MAX_TRACK_FRAMES {
        return Err(format!("{frames} frames per row"));
    }
    if rows > DIRECTIONS.len() {
        return Err(format!("{rows} direction rows"));
    }
    let png = reencode(bytes, head)?;
    Ok(Sheet {
        png,
        frames,
        dirs: DIRECTIONS[..rows].to_vec(),
    })
}

/// Bounds for a television picture (`TV_LIMITS` in `shared/office/tvScreen.ts`).
#[derive(Clone, Copy, Debug)]
pub struct ScreenBounds {
    pub max_w: u32,
    pub max_h: u32,
    pub max_frames: u32,
    pub max_pixels: u64,
}

/// `screenFromPng`: the same order of checks, against the grid the client declared.
pub fn screen_from_png(
    bytes: &[u8],
    frame: (i64, i64, i64),
    bounds: ScreenBounds,
    grid: impl Fn(u32, u32, u32) -> (u32, u32),
) -> Result<Vec<u8>, String> {
    if bytes.len() > MAX_TV_PNG_BYTES {
        return Err(format!("over {MAX_TV_PNG_BYTES} bytes"));
    }
    let head = read_png_header(bytes).ok_or("not a PNG")?;
    if head.bit_depth != 8 {
        return Err(format!("bit depth {}", head.bit_depth));
    }
    if head.interlace != 0 {
        return Err("interlaced".into());
    }
    let (width, height) = (head.width, head.height);
    if width < 1 || height < 1 {
        return Err("empty".into());
    }
    if width as u64 * height as u64 > bounds.max_pixels {
        return Err(format!("{width}×{height} is too many pixels"));
    }
    let (w, h, frames) = frame;
    if w < 1 || h < 1 || w > bounds.max_w as i64 || h > bounds.max_h as i64 {
        return Err(format!("frame {w}×{h}"));
    }
    if frames < 1 || frames > bounds.max_frames as i64 {
        return Err(format!("{frames} frames"));
    }
    let want = grid(w as u32, h as u32, frames as u32);
    if (width, height) != want {
        return Err(format!("{width}×{height} is not {frames} frames of {w}×{h}"));
    }
    reencode(bytes, head)
}

/// Decode to RGBA8 and write it back out. Only reached after the header checks, with a decoder
/// memory limit derived from the checked dimensions as a second line.
fn reencode(bytes: &[u8], head: PngHeader) -> Result<Vec<u8>, String> {
    let (w, h) = (head.width, head.height);
    let rgba = decode_rgba(bytes, w, h).map_err(|e| format!("undecodable ({e})"))?;
    encode_rgba(&rgba, w, h).map_err(|e| format!("undecodable ({e})"))
}

/// Decode a PNG into RGBA8 of the expected size.
pub fn decode_rgba(bytes: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let limit = (w as usize) * (h as usize) * 8 + 1024 * 1024;
    let mut dec = png::Decoder::new_with_limits(std::io::Cursor::new(bytes), png::Limits { bytes: limit });
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let size = reader.output_buffer_size().ok_or("output too large")?;
    let mut buf = vec![0u8; size];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    if info.width != w || info.height != h || info.bit_depth != png::BitDepth::Eight {
        return Err("geometry changed while decoding".into());
    }
    let px = (w as usize) * (h as usize);
    let data = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => data.chunks_exact(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("palette not expanded".into()),
    };
    if rgba.len() != px * 4 {
        return Err("short image data".into());
    }
    Ok(rgba)
}

/// Encode RGBA8. No filtering: the TypeScript wrote `filterType: 0` because pngjs's default cost
/// 5× on pixel art.
pub fn encode_rgba(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_filter(png::Filter::NoFilter);
        let mut wr = enc.write_header().map_err(|e| e.to_string())?;
        wr.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn png_of(w: u32, h: u32) -> Vec<u8> {
        let px: Vec<u8> = (0..w * h).flat_map(|i| [i as u8, 0x20, 0x40, 0xff]).collect();
        encode_rgba(&px, w, h).unwrap()
    }

    #[test]
    fn a_legal_sheet_is_reencoded_with_its_geometry() {
        let s = sheet_from_png(&png_of(48, 64), 16, 32).unwrap();
        assert_eq!(s.frames, 3);
        assert_eq!(s.dirs, vec!["down", "up"]);
        assert_eq!(read_png_header(&s.png).unwrap().width, 48);
        assert_eq!(
            decode_rgba(&s.png, 48, 64).unwrap(),
            decode_rgba(&png_of(48, 64), 48, 64).unwrap()
        );
    }

    #[test]
    fn a_bomb_is_refused_from_its_header_alone() {
        // A valid header claiming 30000×30000, followed by nothing a decoder could use.
        let mut b = png_of(16, 32);
        b[16..20].copy_from_slice(&30000u32.to_be_bytes());
        b[20..24].copy_from_slice(&30000u32.to_be_bytes());
        b.truncate(73);
        let e = sheet_from_png(&b, 16, 32).unwrap_err();
        assert!(e.contains("pixels"), "{e}");
    }

    #[test]
    fn the_cheap_checks_say_why() {
        assert_eq!(sheet_from_png(b"GIF89a....", 16, 32).unwrap_err(), "not a PNG");
        assert!(
            sheet_from_png(&vec![0u8; MAX_SHEET_PNG_BYTES + 1], 16, 32)
                .unwrap_err()
                .starts_with("over")
        );
        assert!(
            sheet_from_png(&png_of(17, 32), 16, 32)
                .unwrap_err()
                .contains("whole number")
        );
        assert!(
            sheet_from_png(&png_of(16, 32 * 5), 16, 32)
                .unwrap_err()
                .contains("direction rows")
        );
        assert!(
            sheet_from_png(&png_of(16, 32), 65, 32)
                .unwrap_err()
                .starts_with("frame")
        );
        let mut interlaced = png_of(16, 32);
        interlaced[28] = 1;
        assert_eq!(sheet_from_png(&interlaced, 16, 32).unwrap_err(), "interlaced");
        let mut corrupt = png_of(16, 32);
        let n = corrupt.len();
        corrupt[n - 20] ^= 0xff;
        corrupt[40] ^= 0xff;
        assert!(sheet_from_png(&corrupt, 16, 32).unwrap_err().starts_with("undecodable"));
    }

    #[test]
    fn a_screen_must_match_its_declared_grid() {
        let b = ScreenBounds {
            max_w: 128,
            max_h: 96,
            max_frames: 48,
            max_pixels: 1 << 22,
        };
        let grid = |w: u32, h: u32, f: u32| (w * f.min(8), h * f.div_ceil(8));
        assert!(screen_from_png(&png_of(64, 48), (32, 48, 2), b, grid).is_ok());
        assert!(screen_from_png(&png_of(64, 48), (32, 48, 3), b, grid).is_err());
        assert!(screen_from_png(&png_of(64, 48), (200, 48, 1), b, grid).is_err());
    }
}
