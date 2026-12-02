//! CONFERENCE-129 / DEV-MEDIA-5: an absurd file fails with a message or costs a bounded amount, it
//! never exhausts memory. Lives in its own test binary so the process's peak RSS means something.

use pa_media::gif::{self, GifError};
use pa_media::tv::pack_picture;

/// Packs `(value, width)` pairs LSB first, the way GIF writes LZW codes.
struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            acc: 0,
            n: 0,
        }
    }
    fn put(&mut self, v: u32, width: u32) {
        self.acc |= (v as u64) << self.n;
        self.n += width;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

/// An LZW stream (min code size 8) that decodes to ever longer runs of zeros until the table is
/// full, then re-emits the longest entry (code 4095, 4094 zeros) `repeats` times: 12 bits of input
/// for about 4094 pixels of output. This is the amplification the review reproduced.
fn amplifying_stream(repeats: usize) -> Vec<u8> {
    let mut b = Bits::new();
    b.put(256, 9); // clear
    b.put(0, 9); // literal 0
    for k in 258..4096u32 {
        let width = match k {
            0..=511 => 9,
            512..=1023 => 10,
            1024..=2047 => 11,
            _ => 12,
        };
        b.put(k, width);
    }
    for _ in 0..repeats {
        b.put(4095, 12);
    }
    b.finish()
}

fn le16(v: u16) -> [u8; 2] {
    v.to_le_bytes()
}

/// A GIF of `frames` identical images of `fw` x `fh` on a `sw` x `sh` screen, all sharing `stream`.
fn gif_with(
    sw: u16,
    sh: u16,
    frames: usize,
    fw: u16,
    fh: u16,
    left: u16,
    top: u16,
    stream: &[u8],
) -> Vec<u8> {
    let mut g = b"GIF89a".to_vec();
    g.extend(le16(sw));
    g.extend(le16(sh));
    g.extend([0x80, 0, 0]); // a global palette of two colours
    g.extend([255, 0, 0, 0, 0, 255]);
    for _ in 0..frames {
        g.push(0x2c);
        g.extend(le16(left));
        g.extend(le16(top));
        g.extend(le16(fw));
        g.extend(le16(fh));
        g.push(0);
        g.push(8);
        for chunk in stream.chunks(255) {
            g.push(chunk.len() as u8);
            g.extend(chunk);
        }
        g.push(0);
    }
    g.push(0x3b);
    g
}

/// Peak resident set of this process in MiB (`VmHWM`), where the platform says.
fn peak_rss_mib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib / 1024)
}

#[test]
fn conference_129_a_huge_descriptor_on_a_tiny_screen_stays_small_and_fast() {
    // 376 KB of input; the review measured 2.0 s and a 929 MB peak for this before the fix.
    let stream = amplifying_stream(250_000);
    assert!(stream.len() > 370_000);
    let bytes = gif_with(1, 1, 1, 65535, 65535, 0, 0, &stream);
    let before = peak_rss_mib();
    let t = std::time::Instant::now();
    let packed = pack_picture(&bytes, "image/gif").expect("a legal file decodes");
    let took = t.elapsed();
    assert_eq!((packed.frame_w, packed.frame_h), (1, 1));
    assert!(took.as_secs_f64() < 1.0, "took {took:?}");
    if let (Some(a), Some(b)) = (before, peak_rss_mib()) {
        assert!(
            b < 150 && b.saturating_sub(a) < 60,
            "peak RSS {a} -> {b} MiB"
        );
    }
    // The pixel that IS visible is the decoded colour: index 0, palette entry 0 (red).
    let frames = gif::decode_gif(&bytes).unwrap();
    assert_eq!(frames[0].image.get(0, 0), [255, 0, 0, 255]);
}

#[test]
fn conference_129_descriptors_that_need_more_work_than_the_budget_are_refused() {
    // Three 65535x65535 images on a 4096x4096 screen: 3 x 4096 visible rows x 65535 = 805 M pixels
    // of LZW work against a 400 M budget.
    let stream = amplifying_stream(1000);
    let bytes = gif_with(4096, 4096, 3, 65535, 65535, 0, 0, &stream);
    assert_eq!(gif::parse_gif(&bytes).unwrap_err(), GifError::TooLarge);
    assert_eq!(
        pack_picture(&bytes, "image/gif").unwrap_err().to_string(),
        GifError::TooLarge.to_string()
    );
}

#[test]
fn conference_129_five_thousand_hostile_frames_are_bounded_too() {
    // The frame cap alone allowed 5000 of them; each now costs at most one visible row of 65535.
    let stream = amplifying_stream(40);
    let bytes = gif_with(1, 1, 5000, 65535, 65535, 0, 0, &stream);
    let t = std::time::Instant::now();
    let r = pack_picture(&bytes, "image/gif");
    assert!(t.elapsed().as_secs_f64() < 10.0, "took {:?}", t.elapsed());
    // 5000 x 65535 = 327 M pixels fits the budget, so this is decoded, and the frames thinned to 48.
    let p = r.expect("within the budget");
    assert_eq!(p.delays.len(), 48);
}

#[test]
fn an_image_placed_off_the_screen_decodes_nothing() {
    let stream = amplifying_stream(1000);
    for (left, top) in [(8, 0), (0, 8), (500, 500)] {
        let bytes = gif_with(8, 8, 1, 60000, 60000, left, top, &stream);
        let frames = gif::decode_gif(&bytes).unwrap();
        assert!(
            frames[0].image.pixels.iter().all(|&b| b == 0),
            "({left},{top})"
        );
    }
}
