//! The pure functions against the tables recorded from the TypeScript: the warp curves, the band
//! scroll, the marker resolution, the sip loop and the helmet (render.md 8.1).
#![allow(missing_docs, clippy::print_stderr)]

mod common;

use common::fixtures_dir;
use pa_drawlist::helmet::{derive_colours, paint};
use pa_drawlist::markers::{marker_resolution, sip_offset};
use pa_drawlist::warpfx::{self, NO_TRANSFORM};
use serde_json::Value;

fn pure() -> Value {
    let p = fixtures_dir().join("render/render_pure.json");
    serde_json::from_str(
        &std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
    )
    .unwrap()
}

/// The recorded `Math.pow`/`cos` come from V8's fdlibm and ours from the system libm: equal to the
/// last ulp or so, compared at a relative 1e-12 (the fixture README's stated tolerance).
fn near(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0)
}

/// A number as the fixtures write it: JSON, or `{"$num": "-0" | "NaN" | "Infinity" ...}` for the ones
/// JSON cannot say.
fn f(v: &Value) -> f64 {
    if let Some(n) = v.as_f64() {
        return n;
    }
    match v["$num"].as_str() {
        Some("-0") => -0.0,
        Some("NaN") => f64::NAN,
        Some("Infinity") => f64::INFINITY,
        Some("-Infinity") => f64::NEG_INFINITY,
        _ => panic!("not a number: {v}"),
    }
}

#[test]
fn render_34_band_scroll_y_matches_the_recorded_table() {
    let d = pure();
    let rows = d["warpBandScrollY"].as_array().unwrap();
    assert!(rows.len() > 300);
    for r in rows {
        let i = &r["input"];
        let got = warpfx::band_scroll_y(f(&i["progress"]), f(&i["frameH"]), f(&i["bandPx"]));
        assert!(near(got, f(&r["expect"])), "{i}: {got} vs {}", r["expect"]);
    }
}

#[test]
fn render_34_band_scroll_x_matches_the_recorded_table() {
    let d = pure();
    let rows = d["warpBandScrollX"].as_array().unwrap();
    assert!(!rows.is_empty());
    for r in rows {
        let i = &r["input"];
        let got = warpfx::band_scroll_x(f(&i["id"]), f(&i["frameW"]) as u32);
        assert_eq!(got, f(&r["expect"]), "{i}");
    }
}

#[test]
fn render_34_the_warp_curves_match_the_recorded_tables_for_every_style_and_phase() {
    let d = pure();
    let curves = d["warpCurves"].as_array().unwrap();
    assert_eq!(
        curves.len(),
        20,
        "ten styles (six real, four odd) times two phases"
    );
    let mut checked = 0usize;
    for c in curves {
        let style = c["warpStyle"].as_str().unwrap_or("");
        let spawn = c["matrixEffect"] == "spawn";
        let timers = c["timers"].as_array().unwrap();
        let alpha = c["bodyAlpha"].as_array().unwrap();
        let tr = c["bodyTransform"].as_array().unwrap();
        for (i, t) in timers.iter().enumerate() {
            let t = f(t);
            let got = warpfx::body_alpha(style, spawn, t);
            assert!(
                near(got, f(&alpha[i])),
                "{style} {spawn} alpha at {t}: {got} vs {}",
                alpha[i]
            );
            let b = warpfx::body_transform(style, spawn, t);
            let want = &tr[i];
            assert!(near(b.scale_x, f(&want["scaleX"])), "{style} sx at {t}");
            assert!(near(b.scale_y, f(&want["scaleY"])), "{style} sy at {t}");
            assert!(near(b.angle, f(&want["angle"])), "{style} angle at {t}");
            assert!(near(b.darken, f(&want["darken"])), "{style} darken at {t}");
            checked += 4;
        }
        for (id, series) in c["overlayAlpha"].as_object().unwrap() {
            let id: i32 = id.parse().unwrap();
            for (i, t) in timers.iter().enumerate() {
                let got = warpfx::overlay_alpha(style, id, f(t));
                assert_eq!(
                    got,
                    f(&series.as_array().unwrap()[i]),
                    "{style} overlay id {id} at {t}"
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 20_000, "{checked}");
    // The identity transform is what every other style gets.
    assert_eq!(warpfx::body_transform("phoenix", true, 0.3), NO_TRANSFORM);
}

#[test]
fn render_33_marker_resolution_matches_the_recorded_table() {
    let d = pure();
    let rows = d["markerResolution"].as_array().unwrap();
    assert!(rows.len() > 400);
    for r in rows {
        let want = f(&r["expect"]);
        if want.is_nan() {
            // `Math.max(1, Math.min(16, NaN))` is NaN; a u32 cannot be, and nothing draws at a NaN
            // zoom: the default view's resolution stands in.
            assert_eq!(marker_resolution(f(&r["input"])), 1);
            continue;
        }
        assert_eq!(
            f64::from(marker_resolution(f(&r["input"]))),
            want,
            "zoom {}",
            r["input"]
        );
    }
}

#[test]
fn render_33_the_sip_loop_matches_the_recorded_table_for_every_millisecond() {
    let p = fixtures_dir().join("../crates/pa-drawlist/tests/fixtures/sip.json");
    let d: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    assert_eq!(f(&d["period"]), 2200.0);
    let rows = d["rows"].as_array().unwrap();
    assert!(rows.len() > 6600);
    for r in rows {
        let (now, rot, lift) = (f(&r[0]), f(&r[1]), f(&r[2]));
        let (grot, glift) = sip_offset(now);
        assert!(near(grot, rot), "rot at {now}: {grot} vs {rot}");
        assert!(near(glift, lift), "lift at {now}: {glift} vs {lift}");
    }
}

fn grid(v: &Value) -> Vec<Vec<String>> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|row| {
            row.as_array()
                .unwrap()
                .iter()
                .map(|c| c.as_str().unwrap().to_owned())
                .collect()
        })
        .collect()
}

#[test]
fn render_40_every_helmet_paints_the_recorded_grid() {
    let d = pure();
    let rows = d["helmetPaint"].as_array().unwrap();
    assert_eq!(rows.len(), 180, "60 helmets at three sizes");
    for r in rows {
        let i = &r["input"];
        let s = &i["style"];
        let got = paint(
            s["shell"].as_str().unwrap(),
            s["trim"].as_str().unwrap(),
            s["pattern"].as_str().unwrap(),
            f(&i["size"]) as usize,
        );
        assert_eq!(got, grid(&r["expect"]), "{} at {}", i["id"], i["size"]);
    }
}

#[test]
fn render_40_the_colours_read_off_every_bundled_sheet_are_the_recorded_ones() {
    let d = pure();
    let rows = d["derivedHelmet"].as_array().unwrap();
    assert_eq!(rows.len(), 13);
    for r in rows {
        // `derivedHelmet(skin, null)`: a skin with no template.
        let pixels = if r["input"]["pixels"].is_null() {
            Vec::new()
        } else {
            grid(&r["input"]["pixels"])
        };
        let (shell, trim) = derive_colours(&pixels);
        assert_eq!(
            shell,
            r["expect"]["shell"].as_str().unwrap(),
            "{}",
            r["input"]["skin"]
        );
        assert_eq!(
            trim,
            r["expect"]["trim"].as_str().unwrap(),
            "{}",
            r["input"]["skin"]
        );
    }
}

#[test]
fn render_40_a_helmet_painted_from_derived_colours_is_the_recorded_grid() {
    let d = pure();
    let rows = d["helmetPaintDerived"].as_array().unwrap();
    assert_eq!(rows.len(), 13);
    for r in rows {
        let i = &r["input"];
        let got = paint(
            i["colours"]["shell"].as_str().unwrap(),
            i["colours"]["trim"].as_str().unwrap(),
            i["pattern"].as_str().unwrap(),
            f(&i["size"]) as usize,
        );
        assert_eq!(got, grid(&r["expect"]));
    }
}
