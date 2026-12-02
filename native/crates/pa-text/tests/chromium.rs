//! Layout and direction against recorded Chromium output (`oracle/capture.sh`, headless Chromium
//! with the same font files).
//!
//! What is compared, per case: the paragraph direction (`getComputedStyle(div).direction` of a
//! `dir="auto"` element), the number of lines, and for every cluster the x extent and the line it
//! is on, from `Range.getClientRects` over the characters of that cluster. Chromium splits a
//! ligature between its characters; a cluster here is the unit the shaper produced, so the
//! Chromium rects of its characters are united before comparing.

#![allow(clippy::chunks_exact_to_as_chunks, clippy::print_stderr)]

mod common;

use pa_text::*;
use serde_json::Value;

const TOL: f32 = 1.0;

fn fixture() -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/chromium.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("run oracle/capture.sh")).unwrap()
}

fn rect(v: &Value) -> [f32; 4] {
    let a = v.as_array().unwrap();
    [0, 1, 2, 3].map(|i| a[i].as_f64().unwrap() as f32)
}

fn union(rs: &[[f32; 4]]) -> Option<[f32; 4]> {
    rs.iter().copied().reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    })
}

/// Compares every character of every case in `fx[key]` with a layout made at `scale`.
///
/// Per CHARACTER, not per cluster: Chromium reports one rect per code point. Where a cluster holds
/// several (a combining mark, a ZWJ sequence, a regional-indicator pair) it gives each of them the
/// cluster's whole box, so each must equal our cluster rect. Where it divides a ligature between
/// its characters, the pieces have to be equal shares of ours, which is what a browser does and
/// what a caret needs.
fn compare_with_chromium(key: &str, scale: f32) {
    let fx = fixture();
    let mut sys = common::system();
    let mut failures: Vec<String> = Vec::new();
    let (mut clusters, mut chars_checked, mut split_chars) = (0usize, 0usize, 0usize);
    for case in fx[key].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let text = case["text"].as_str().unwrap();
        let size = case["size"].as_f64().unwrap() as f32;
        let width = case["width"].as_f64().map(|w| w as f32);
        let l = sys.layout_scaled(
            &RichText::plain(text),
            TextParams {
                size,
                line_height: 0.0,
                color: [255; 4],
            },
            width,
            Align::Start,
            scale,
        );
        let want_dir = case["direction"].as_str().unwrap();
        let got_dir = if l.direction() == Direction::Rtl {
            "rtl"
        } else {
            "ltr"
        };
        if want_dir != got_dir {
            failures.push(format!("{id}: direction {got_dir}, Chromium {want_dir}"));
        }
        let chars = case["chars"].as_array().unwrap();
        let bounds = l.boundaries();
        for w in bounds.windows(2) {
            let (s, e) = (w[0], w[1]);
            // The Chromium rects of each character of this cluster; zero-width ones (controls,
            // ZWJ on its own) have no box in either engine.
            let per_char: Vec<(usize, Vec<[f32; 4]>)> = chars
                .iter()
                .filter_map(|ch| {
                    let b = ch["byte"].as_u64().unwrap() as usize;
                    (b >= s && b < e).then(|| {
                        let mut r: Vec<[f32; 4]> =
                            ch["rects"].as_array().unwrap().iter().map(rect).collect();
                        r.retain(|r| r[2] - r[0] > 0.01);
                        (b, r)
                    })
                })
                .collect();
            let all: Vec<[f32; 4]> = per_char
                .iter()
                .flat_map(|(_, r)| r.iter().copied())
                .collect();
            let Some(wu) = union(&all) else {
                // Chromium drew no box (a control, a lone ZWJ): ours may have one, but it must be
                // for a character that has no width of its own in a browser.
                let silent = text[s..e].chars().all(|c| {
                    c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{061c}')
                });
                if !silent {
                    failures.push(format!(
                        "{id}: cluster {s}..{e} {:?} has no Chromium box",
                        &text[s..e]
                    ));
                }
                continue;
            };
            let mine = l.selection_rects(s..e);
            let Some(mu) = union(&mine) else {
                failures.push(format!(
                    "{id}: cluster {s}..{e} has no rect (Chromium {wu:?})"
                ));
                continue;
            };
            clusters += 1;
            let same =
                |a: [f32; 4], b: [f32; 4]| (a[0] - b[0]).abs().max((a[2] - b[2]).abs()) <= TOL;
            // Vertically Chromium's range box is the font's own box, ours is the line box: the
            // glyph box must sit inside ours.
            let inside = wu[1] >= mu[1] - TOL && wu[3] <= mu[3] + TOL;
            if !same(mu, wu) || !inside {
                failures.push(format!(
                    "{id}: cluster {s}..{e} {:?}: ours {mu:?} Chromium {wu:?}",
                    &text[s..e]
                ));
                continue;
            }
            // One by one. A character with a box of its own either carries the cluster's box
            // (the usual case) or is an equal share of it.
            let boxed: Vec<[f32; 4]> = per_char.iter().filter_map(|(_, r)| union(r)).collect();
            let n = boxed.len();
            let whole = boxed.iter().all(|r| same(*r, mu));
            if whole {
                chars_checked += n;
            } else if n > 1 {
                let share = (mu[2] - mu[0]) / n as f32;
                for r in &boxed {
                    split_chars += 1;
                    if ((r[2] - r[0]) - share).abs() > TOL {
                        failures.push(format!(
                            "{id}: cluster {s}..{e} {:?}: a character is {:.1} wide, an equal share of ours is {share:.1} (Chromium {boxed:?})",
                            &text[s..e],
                            r[2] - r[0]
                        ));
                    }
                }
                chars_checked += n;
            } else {
                chars_checked += n;
            }
        }
    }
    assert!(clusters > 500, "only {clusters} clusters compared");
    assert!(
        chars_checked >= clusters,
        "{chars_checked} characters, {clusters} clusters"
    );
    eprintln!(
        "{key} at scale {scale}: {clusters} clusters, {chars_checked} characters, {split_chars} of them in a split ligature"
    );
    assert!(
        failures.is_empty(),
        "{} mismatches of {clusters} clusters:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn bidi_layout_matches_chromium() {
    compare_with_chromium("layout", 1.0);
}

/// The same cases on a 2x display, the case a HiDPI laptop is in. Chromium positions glyphs on the
/// device grid with subpixel advances, so its CSS-pixel boxes equal the 1x ones, and a layout shaped
/// at two physical pixels per logical one has to land on them within a pixel.
#[test]
fn bidi_layout_matches_chromium_at_device_scale_two() {
    compare_with_chromium("layout2", 2.0);
}

#[test]
fn line_counts_match_chromium() {
    let fx = fixture();
    let mut sys = common::system();
    for case in fx["layout"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let text = case["text"].as_str().unwrap();
        let size = case["size"].as_f64().unwrap() as f32;
        let width = case["width"].as_f64().map(|w| w as f32);
        let l = sys.layout(
            &RichText::plain(text),
            TextParams {
                size,
                line_height: 0.0,
                color: [255; 4],
            },
            width,
            Align::Start,
        );
        // Chromium's box height is lines x line height (every line is one font height here, or
        // one emoji-inflated height); ours the same arithmetic.
        let box_h = case["box"].as_array().unwrap()[1].as_f64().unwrap() as f32;
        assert!(
            (l.size().1 - box_h).abs() <= 1.0,
            "{id}: height {} vs Chromium {box_h} ({} lines)",
            l.size().1,
            l.line_count()
        );
    }
}

#[test]
fn dir_auto_matches_chromium_on_the_corpus() {
    let fx = fixture();
    let corpus = fx["dirAuto"].as_array().unwrap();
    assert!(corpus.len() >= 200, "corpus has {} strings", corpus.len());
    let mut bad = Vec::new();
    let (mut rtl, mut ltr) = (0, 0);
    for c in corpus {
        let s = c["text"].as_str().unwrap();
        let want = c["direction"].as_str().unwrap();
        if want == "rtl" {
            rtl += 1
        } else {
            ltr += 1
        }
        let got = if base_direction(s) == Direction::Rtl {
            "rtl"
        } else {
            "ltr"
        };
        if got != want {
            bad.push(format!("{s:?}: ours {got}, Chromium {want}"));
        }
    }
    assert!(
        rtl > 40 && ltr > 40,
        "corpus is lopsided: {rtl} rtl, {ltr} ltr"
    );
    assert!(
        bad.is_empty(),
        "{} of {} differ:\n{}",
        bad.len(),
        corpus.len(),
        bad.join("\n")
    );
}
