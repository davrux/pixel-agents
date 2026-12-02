//! Pixel formats between our frames (RGBA, BGRA) and libwebrtc's I420, through libyuv
//! (`libwebrtc::native::yuv_helper`), which is also what the browser's capture path uses.

use libwebrtc::native::yuv_helper;
use libwebrtc::video_frame::{
    I420Buffer, VideoBuffer, VideoFormatType, native::VideoFrameBufferExt,
};

/// RGBA (straight alpha, alpha ignored) to an I420 buffer.
pub fn rgba_to_i420(rgba: &[u8], w: u32, h: u32) -> I420Buffer {
    let mut buf = I420Buffer::new(w, h);
    let (sy, su, sv) = buf.strides();
    let (y, u, v) = buf.data_mut();
    // libyuv names formats by little-endian word: its ABGR is bytes R, G, B, A.
    yuv_helper::abgr_to_i420(rgba, w * 4, y, sy, u, su, v, sv, w as i32, h as i32);
    buf
}

/// BGRA bytes (a desktop capturer's frame) to an I420 buffer.
pub fn bgra_to_i420(bgra: &[u8], w: u32, h: u32) -> I420Buffer {
    let mut buf = I420Buffer::new(w, h);
    let (sy, su, sv) = buf.strides();
    let (y, u, v) = buf.data_mut();
    yuv_helper::argb_to_i420(bgra, w * 4, y, sy, u, su, v, sv, w as i32, h as i32);
    buf
}

/// An I420 buffer to RGBA bytes (opaque).
pub fn to_rgba(buf: &I420Buffer) -> Vec<u8> {
    let (w, h) = (buf.width(), buf.height());
    let mut out = vec![0u8; w as usize * h as usize * 4];
    buf.to_argb(VideoFormatType::ABGR, &mut out, w * 4, w as i32, h as i32);
    out
}

/// Scales an I420 buffer down to fit `max_w x max_h`, keeping the aspect ratio (a buffer that
/// already fits is returned as it is).
pub fn fit_i420(mut buf: I420Buffer, max_w: u32, max_h: u32) -> I420Buffer {
    let (w, h) = (buf.width(), buf.height());
    if w <= max_w && h <= max_h {
        return buf;
    }
    let k = (f64::from(max_w) / f64::from(w)).min(f64::from(max_h) / f64::from(h));
    let (nw, nh) = (
        (((f64::from(w) * k).round() as u32).max(2)) & !1,
        (((f64::from(h) * k).round() as u32).max(2)) & !1,
    );
    buf.scale(nw as i32, nh as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat colour survives RGBA -> I420 -> RGBA within the studio-swing rounding of BT.601.
    #[test]
    fn rgba_roundtrips_through_i420_with_the_right_channel_order() {
        for rgb in [
            [200u8, 30, 30],
            [30, 200, 30],
            [30, 30, 200],
            [128, 128, 128],
        ] {
            let (w, h) = (16u32, 16u32);
            let mut rgba = Vec::new();
            for _ in 0..w * h {
                rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
            let buf = rgba_to_i420(&rgba, w, h);
            let back = to_rgba(&buf);
            for k in 0..3 {
                let d = i32::from(back[k]) - i32::from(rgb[k]);
                assert!(
                    d.abs() <= 6,
                    "{rgb:?} -> {:?}: channel {k} off by {d}",
                    &back[..4]
                );
            }
            assert_eq!(back[3], 255);
        }
    }

    #[test]
    fn bgra_has_blue_first() {
        let (w, h) = (16u32, 16u32);
        let mut bgra = Vec::new();
        for _ in 0..w * h {
            bgra.extend_from_slice(&[200, 30, 30, 255]); // blue-ish in BGRA order
        }
        let back = to_rgba(&bgra_to_i420(&bgra, w, h));
        assert!(back[2] > 150 && back[0] < 80, "{:?}", &back[..4]);
    }

    #[test]
    fn fit_scales_down_only() {
        let big = fit_i420(I420Buffer::new_black(3840, 2160), 1920, 1080);
        assert_eq!((big.width(), big.height()), (1920, 1080));
        let small = fit_i420(I420Buffer::new_black(640, 360), 1920, 1080);
        assert_eq!((small.width(), small.height()), (640, 360));
    }
}
