//! The television picture packer (`client/src/media/tvPicture.ts`, EDITORS-62, EDITORS-64): any
//! picture or GIF turned into one PNG grid of equal frames plus a delay per frame, bounded
//! 128×96 × 48 frames and 2048 px wide. CPU-heavy: the dialog runs it off the UI thread.

use super::resize::scale_pixels;
use super::{MediaError, RgbaImage, decode_still, encode_png, gif};
use crate::shared::{TV_MAX_FRAMES, fit_frame, thin_frames, tv_frame_delay, tv_frame_rect, tv_grid};

/// `MAX_FILE_BYTES`: a bigger file is refused before it is read.
pub const MAX_INPUT_BYTES: usize = 50 * 1024 * 1024;

/// A packed picture ready for `POST /tv/screen`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedTv {
    pub png: Vec<u8>,
    pub frame_w: u32,
    pub frame_h: u32,
    pub delays: Vec<u32>,
}

impl PackedTv {
    /// `JSON.stringify({ticket, frameW, frameH, delays})`, keys in that order.
    pub fn upload_header(&self, ticket: &str) -> String {
        let delays: Vec<String> = self.delays.iter().map(u32::to_string).collect();
        format!(
            "{{\"ticket\":{},\"frameW\":{},\"frameH\":{},\"delays\":[{}]}}",
            serde_json::Value::String(ticket.to_owned()),
            self.frame_w,
            self.frame_h,
            delays.join(",")
        )
    }
}

/// `packTvPicture`: a GIF (by its six signature bytes, never by name or type) through our own
/// decoder, anything else as a still.
pub fn pack_picture(bytes: &[u8]) -> Result<PackedTv, MediaError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(MediaError::TooLarge);
    }
    if gif::is_gif(bytes) {
        return pack_gif(bytes);
    }
    let still = decode_still(bytes)?;
    let (fw, fh) = fit_frame(still.width, still.height);
    let (_, _, gw, gh) = tv_grid(fw, fh, 1);
    let mut sheet = RgbaImage::new(gw, gh);
    blit(
        &mut sheet,
        &scale_pixels(&still.pixels, still.width, still.height, fw, fh),
        0,
        0,
    );
    finish(sheet, fw, fh, vec![tv_frame_delay(0.0)])
}

fn pack_gif(bytes: &[u8]) -> Result<PackedTv, MediaError> {
    let parsed = gif::parse_gif(bytes)?;
    let raw: Vec<f64> = parsed.frames.iter().map(|f| f64::from(f.delay)).collect();
    let (keep, delays) = thin_frames(&raw, TV_MAX_FRAMES);
    let mut slot = vec![usize::MAX; parsed.frames.len()];
    for (k, &src) in keep.iter().enumerate() {
        slot[src] = k;
    }
    let (fw, fh) = fit_frame(parsed.width, parsed.height);
    let (cols, _, gw, gh) = tv_grid(fw, fh, delays.len());
    let mut sheet = RgbaImage::new(gw, gh);
    gif::render_gif(
        &parsed,
        bytes,
        |i| slot[i] != usize::MAX,
        |i, rgba| {
            let (x, y) = tv_frame_rect(slot[i], fw, fh, cols);
            blit(
                &mut sheet,
                &scale_pixels(rgba, parsed.width, parsed.height, fw, fh),
                x,
                y,
            );
        },
    );
    finish(sheet, fw, fh, delays)
}

fn blit(dst: &mut RgbaImage, src: &RgbaImage, x: u32, y: u32) {
    let row_bytes = src.width as usize * 4;
    for row in 0..src.height as usize {
        let d = ((y as usize + row) * dst.width as usize + x as usize) * 4;
        let s = row * row_bytes;
        dst.pixels[d..d + row_bytes].copy_from_slice(&src.pixels[s..s + row_bytes]);
    }
}

/// A canvas stores premultiplied colour, so a fully transparent pixel reads back `0,0,0,0`.
fn finish(mut sheet: RgbaImage, fw: u32, fh: u32, delays: Vec<u32>) -> Result<PackedTv, MediaError> {
    for px in sheet.pixels.chunks_exact_mut(4) {
        if px[3] == 0 {
            px[..3].fill(0);
        }
    }
    let png = encode_png(&sheet).map_err(|_| MediaError::Encode("could not encode".into()))?;
    Ok(PackedTv {
        png,
        frame_w: fw,
        frame_h: fh,
        delays,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_key_order() {
        let p = PackedTv {
            png: vec![],
            frame_w: 4,
            frame_h: 3,
            delays: vec![100, 250],
        };
        assert_eq!(
            p.upload_header("t\"x"),
            r#"{"ticket":"t\"x","frameW":4,"frameH":3,"delays":[100,250]}"#
        );
    }

    #[test]
    fn a_still_becomes_one_frame() {
        let mut img = RgbaImage::new(256, 96);
        img.pixels
            .chunks_exact_mut(4)
            .for_each(|p| p.copy_from_slice(&[200, 10, 10, 255]));
        let png = encode_png(&img).unwrap();
        let p = pack_picture(&png).unwrap();
        assert_eq!((p.frame_w, p.frame_h, p.delays.clone()), (128, 48, vec![100]));
        let back = super::super::decode_png(&p.png).unwrap();
        assert_eq!((back.width, back.height), (128, 48));
        assert_eq!(back.get(5, 5), [200, 10, 10, 255]);
    }

    #[test]
    fn junk_is_not_a_picture() {
        assert_eq!(
            pack_picture(b"hello").unwrap_err().to_string(),
            "That file is not a picture this browser can open."
        );
    }
}
