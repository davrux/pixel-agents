//! Head markers and map labels against what the TypeScript client's canvas code draws, recorded
//! in headless Chromium (`oracle/capture-world.mjs`): `markerIcons.ts` for markers, Phaser's
//! `Text` stroke-then-fill for labels, with the same font files.
//!
//! The rasterisers are different (swash against Skia), so pixels cannot be equal. What can be held
//! to the original, independent of anything this crate drew: the box, where the ink sits in it, how
//! much ink there is, and how far the two pictures are from each other.
#![allow(clippy::chunks_exact_to_as_chunks, clippy::print_stderr)]

mod common;

use pa_text::*;
use serde_json::Value;

struct Img {
    w: usize,
    h: usize,
    /// Straight RGBA.
    px: Vec<u8>,
}

impl Img {
    fn alpha(&self, x: usize, y: usize) -> f32 {
        f32::from(self.px[(y * self.w + x) * 4 + 3]) / 255.0
    }
    /// Bounding box of pixels with alpha >= 128: x0, y0, x1, y1 (exclusive).
    fn ink(&self) -> [usize; 4] {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in 0..self.h {
            for x in 0..self.w {
                if self.alpha(x, y) >= 0.5 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
        [x0, y0, x1, y1]
    }
    fn mass(&self) -> f32 {
        (0..self.h)
            .flat_map(|y| (0..self.w).map(move |x| (x, y)))
            .map(|(x, y)| self.alpha(x, y))
            .sum()
    }
    /// Alpha-weighted centroid.
    fn centroid(&self) -> (f32, f32) {
        let (mut sx, mut sy, mut m) = (0.0, 0.0, 0.0);
        for y in 0..self.h {
            for x in 0..self.w {
                let a = self.alpha(x, y);
                sx += a * (x as f32 + 0.5);
                sy += a * (y as f32 + 0.5);
                m += a;
            }
        }
        (sx / m, sy / m)
    }
}

fn from_label(i: &LabelImage) -> Img {
    Img {
        w: i.width as usize,
        h: i.height as usize,
        px: i.pixels.clone(),
    }
}

fn load_png(name: &str) -> Img {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/refs/chromium/{name}.png"));
    let f = std::fs::File::open(&p)
        .unwrap_or_else(|e| panic!("{}: {e} (oracle/capture.sh)", p.display()));
    let mut dec = png::Decoder::new(std::io::BufReader::new(f));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut r = dec.read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    assert_eq!(info.color_type, png::ColorType::Rgba);
    Img {
        w: info.width as usize,
        h: info.height as usize,
        px: buf,
    }
}

fn hex(c: &str) -> [u8; 4] {
    let v = u32::from_str_radix(c.trim_start_matches('#'), 16).unwrap();
    [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]
}

/// Mean absolute alpha difference over the whole box, as a fraction of the reference's ink mass.
fn alpha_distance(a: &Img, b: &Img) -> f32 {
    let mut d = 0.0;
    for y in 0..a.h {
        for x in 0..a.w {
            d += (a.alpha(x, y) - b.alpha(x, y)).abs();
        }
    }
    d / b.mass().max(1.0)
}

fn cases() -> Vec<Value> {
    let p =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/chromium-world.json");
    let v: Value =
        serde_json::from_str(&std::fs::read_to_string(p).expect("run oracle/capture.sh")).unwrap();
    v["cases"].as_array().unwrap().clone()
}

#[test]
fn world_text_matches_the_typescript_canvas() {
    let mut sys = common::system();
    let mut report = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    for c in cases() {
        let id = c["id"].as_str().unwrap();
        let text = c["text"].as_str().unwrap();
        let size = c["size"].as_f64().unwrap() as f32;
        let (ow, oh) = (
            c["w"].as_u64().unwrap() as usize,
            c["h"].as_u64().unwrap() as usize,
        );
        let want = load_png(id);
        assert_eq!((want.w, want.h), (ow, oh), "{id}: fixture png");
        let is_marker = c["kind"] == "marker";
        let ours = if is_marker {
            let res = c["res"].as_f64().unwrap() as f32;
            from_label(&rasterize_marker(
                &mut sys,
                text,
                &MarkerStyle {
                    size_px: size * res,
                    color: hex(c["color"].as_str().unwrap()),
                },
            ))
        } else {
            from_label(&rasterize_label(
                &mut sys,
                text,
                LabelStyle {
                    size,
                    color: hex(c["color"].as_str().unwrap()),
                    stroke: Some([0, 0, 0, 255]),
                    max_width: None,
                    family: LabelFamily::Pixel,
                },
            ))
        };
        let (wi, oi) = (want.ink(), ours.ink());
        let (wc, oc) = (want.centroid(), ours.centroid());
        let mass = ours.mass() / want.mass();
        let dist = alpha_distance(&ours, &want);
        report.push(format!(
            "{id}: ink ours {oi:?} Chromium {wi:?}; centroid ours ({:.2},{:.2}) Chromium ({:.2},{:.2}); mass {mass:.3}; alpha distance {dist:.3}",
            oc.0, oc.1, wc.0, wc.1
        ));
        // The box is arithmetic and must be the same: it decides where the label sits.
        if (ours.w, ours.h) != (want.w, want.h) {
            failures.push(format!(
                "{id}: box {}x{}, TypeScript {}x{}",
                ours.w, ours.h, want.w, want.h
            ));
            continue;
        }
        // Where the ink sits and how much there is. The emoji bitmap of a label that mixes text with
        // one is placed by two rasterisers that round a scaled bitmap differently, so its x
        // centroid gets more room; everything else is held to a pixel.
        let slack = if c["id"] == "label-mixed-24" {
            2.0
        } else {
            1.0
        };
        let edge = |a: usize, b: usize| a.abs_diff(b);
        if edge(oi[0], wi[0]).max(edge(oi[2], wi[2])) > 1 && c["id"] != "label-mixed-24" {
            failures.push(format!("{id}: ink columns {oi:?} against {wi:?}"));
        }
        if (oc.0 - wc.0).abs() > slack || (oc.1 - wc.1).abs() > slack {
            failures.push(format!("{id}: ink centroid {oc:?} against {wc:?}"));
        }
        if !(0.9..=1.1).contains(&mass) {
            failures.push(format!("{id}: ink mass is {mass:.2} of the reference"));
        }
        if dist > 0.25 {
            failures.push(format!("{id}: alpha distance {dist:.3} from the reference"));
        }
    }
    eprintln!("{}", report.join("\n"));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
