//! Shared helpers: the test fonts and a PNG writer.
#![allow(
    dead_code,
    clippy::chunks_exact_to_as_chunks,
    reason = "each test binary uses a subset"
)]

use std::path::PathBuf;
use std::sync::Arc;

use pa_text::{FontSet, TextSystem};

pub fn font_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fonts")
}

pub fn font(name: &str) -> Arc<[u8]> {
    let p = font_dir().join(name);
    std::fs::read(&p)
        .unwrap_or_else(|e| panic!("test font {}: {e}", p.display()))
        .into()
}

/// The pixel font, Hebrew, Arabic, a monospace and the colour emoji font; no system fonts.
pub fn system() -> TextSystem {
    TextSystem::new(FontSet {
        bundled: vec![
            font("FSPixelSansUnicode-Regular.ttf"),
            font("NotoSansHebrew-Regular.ttf"),
            font("NotoSansArabic-Regular.ttf"),
            font("NotoSansMono-Regular.ttf"),
            font("NotoColorEmoji.ttf"),
        ],
        system_fallback: false,
        ..Default::default()
    })
}

pub fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) {
    let f = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(rgba).unwrap();
}

/// Paints a layout's quads (and decorations) from the atlas onto an opaque canvas, the way a
/// painter would: premultiplied source over, mask glyphs tinted by the quad colour.
pub fn paint(
    sys: &mut TextSystem,
    l: &pa_text::Layout,
    w: u32,
    h: u32,
    bg: [u8; 4],
    scale: f32,
) -> Vec<u8> {
    let mut px: Vec<f32> = (0..w * h)
        .flat_map(|_| bg.map(|c| c as f32 / 255.0))
        .collect();
    let put = |px: &mut Vec<f32>, x: i64, y: i64, src: [f32; 4]| {
        if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
            return;
        }
        let i = ((y as u32 * w + x as u32) * 4) as usize;
        let k = 1.0 - src[3];
        for c in 0..3 {
            px[i + c] = src[c] + px[i + c] * k;
        }
        px[i + 3] = 1.0;
    };
    for d in l.decorations() {
        let col = d.color.map(|c| c as f32 / 255.0);
        for y in (d.rect[1] * scale).round() as i64..(d.rect[3] * scale).round() as i64 {
            for x in (d.rect[0] * scale).round() as i64..(d.rect[2] * scale).round() as i64 {
                put(
                    &mut px,
                    x,
                    y,
                    [col[0] * col[3], col[1] * col[3], col[2] * col[3], col[3]],
                );
            }
        }
    }
    let size = sys.atlas().page_size();
    for q in l.quads() {
        let pages = sys.atlas().page_pixels(q.page).unwrap().to_vec();
        let (qw, qh) = ((q.uv[2] - q.uv[0]) as i64, (q.uv[3] - q.uv[1]) as i64);
        for gy in 0..qh {
            for gx in 0..qw {
                let i = (((q.uv[1] as i64 + gy) as u32 * size + (q.uv[0] as i64 + gx) as u32) * 4)
                    as usize;
                let s =
                    [pages[i], pages[i + 1], pages[i + 2], pages[i + 3]].map(|c| c as f32 / 255.0);
                let t = q.color.map(|c| c as f32 / 255.0);
                let src = if q.is_color {
                    s
                } else {
                    [
                        t[0] * s[3] * t[3],
                        t[1] * s[3] * t[3],
                        t[2] * s[3] * t[3],
                        s[3] * t[3],
                    ]
                };
                put(
                    &mut px,
                    (q.pos[0] * scale).round() as i64 + gx,
                    (q.pos[1] * scale).round() as i64 + gy,
                    src,
                );
            }
        }
    }
    px.iter()
        .map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
        .collect()
}

/// Compares `img` with `tests/refs/<name>.png`; `PA_TEXT_BLESS=1` (re)writes the reference. The
/// raster is deterministic CPU code, but float rounding may differ by an architecture's fused
/// multiply-add, so a channel may be off by 2 and 0.5 % of the pixels may differ.
pub fn assert_ref(name: &str, img: &pa_text::LabelImage) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/refs/{name}.png"));
    if std::env::var_os("PA_TEXT_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        write_png(&path, img.width, img.height, &img.pixels);
        return;
    }
    let f = std::fs::File::open(&path)
        .unwrap_or_else(|e| panic!("{}: {e} (PA_TEXT_BLESS=1)", path.display()));
    let mut dec = png::Decoder::new(std::io::BufReader::new(f));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut r = dec.read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    assert_eq!(
        (info.width, info.height),
        (img.width, img.height),
        "{name}: size"
    );
    buf.truncate(info.buffer_size());
    let mut off = 0usize;
    for (a, b) in buf.chunks_exact(4).zip(img.pixels.chunks_exact(4)) {
        let worst = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        if worst > 2 {
            off += 1;
        }
    }
    let total = (img.width * img.height) as usize;
    assert!(
        off * 200 <= total,
        "{name}: {off} of {total} pixels differ from the reference"
    );
}
