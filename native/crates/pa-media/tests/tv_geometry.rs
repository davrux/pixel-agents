//! Television geometry against `fixtures/sharedlogic/tv.json`, recorded from the TypeScript
//! original (`shared/src/office/tvScreen.ts`, plus `fitFrame` and `thinFrames` sliced from
//! `client/src/media/tvPicture.ts`). Inputs use the fixture's tagged JSON (`{"$num":"NaN"}`,
//! `{"$undefined":true}`); [`js_number`] is `Number(value)` for them.
#![allow(clippy::print_stderr)] // the evidence of a run is printed, `--nocapture` shows it

use pa_media::tv::*;
use serde_json::Value;

fn fixture() -> Value {
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/sharedlogic/tv.json"
    );
    serde_json::from_str(&std::fs::read_to_string(p).expect("native/fixtures/sharedlogic/tv.json"))
        .unwrap()
}

fn tagged(v: &Value) -> Option<f64> {
    let o = v.as_object()?;
    if o.get("$undefined").is_some() {
        return Some(f64::NAN);
    }
    match o.get("$num")?.as_str()? {
        "NaN" => Some(f64::NAN),
        "Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        "-0" => Some(-0.0),
        _ => None,
    }
}

/// JavaScript's `Number(value)` for the shapes the fixtures contain.
fn js_number(v: &Value) -> f64 {
    if let Some(t) = tagged(v) {
        return t;
    }
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => *b as u8 as f64,
        Value::Number(n) => n.as_f64().unwrap(),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else {
                t.parse::<f64>().unwrap_or(f64::NAN)
            }
        }
        Value::Array(a) if a.is_empty() => 0.0,
        _ => f64::NAN,
    }
}

fn num(v: &Value) -> f64 {
    tagged(v).unwrap_or_else(|| v.as_f64().unwrap())
}

fn same(a: f64, b: f64) -> bool {
    (a.is_nan() && b.is_nan()) || a == b || (a - b).abs() <= 1e-9
}

#[test]
fn tv_grid_all_cases() {
    let f = fixture();
    let cases = f["tvGrid"].as_array().unwrap();
    assert!(cases.len() > 350);
    for c in cases {
        let i = &c["input"];
        let g = tv_grid(
            i["frameW"].as_u64().unwrap() as u32,
            i["frameH"].as_u64().unwrap() as u32,
            i["frames"].as_u64().unwrap() as usize,
        );
        let e = &c["expect"];
        assert_eq!(
            (
                g.cols as u64,
                g.rows as u64,
                g.width as u64,
                g.height as u64
            ),
            (
                e["cols"].as_u64().unwrap(),
                e["rows"].as_u64().unwrap(),
                e["width"].as_u64().unwrap(),
                e["height"].as_u64().unwrap()
            ),
            "{i}"
        );
    }
}

#[test]
fn tv_frame_rect_cases() {
    let f = fixture();
    let mut skipped = 0;
    for c in f["tvFrameRect"].as_array().unwrap() {
        let i = &c["input"];
        let (idx, cols) = (i["i"].as_i64().unwrap(), i["cols"].as_i64().unwrap());
        if idx < 0 || cols < 1 {
            // DEV-MEDIA-7. Out of the typed domain: the TS yields -16 for index -1 and NaN for zero columns,
            // neither of which any caller produces (cols comes from tv_grid or playback_cols,
            // both at least 1, and an index is a position).
            skipped += 1;
            continue;
        }
        let (x, y) = tv_frame_rect(
            idx as usize,
            i["frameW"].as_u64().unwrap() as u32,
            i["frameH"].as_u64().unwrap() as u32,
            cols as u32,
        );
        assert_eq!(
            (x as f64, y as f64),
            (num(&c["expect"]["x"]), num(&c["expect"]["y"])),
            "{i}"
        );
    }
    assert_eq!(skipped, 2);
    // What the restriction does instead (DEV-MEDIA-7): zero columns behave as one, never NaN or a panic.
    assert_eq!(tv_frame_rect(3, 16, 12, 0), tv_frame_rect(3, 16, 12, 1));
    assert_eq!(tv_frame_rect(3, 16, 12, 0), (0, 36));
}

#[test]
fn tv_frame_delay_cases() {
    let f = fixture();
    for c in f["tvFrameDelay"].as_array().unwrap() {
        let got = tv_frame_delay(js_number(&c["input"]));
        assert_eq!(got as f64, num(&c["expect"]), "{}", c["input"]);
    }
    for (raw, want) in [
        (0.0, 100),
        (10.0, 100),
        (11.0, 11),
        (10000.0, 10000),
        (10001.0, 10000),
        (f64::NAN, 100),
    ] {
        assert_eq!(tv_frame_delay(raw), want, "{raw}");
    }
}

fn rect_object(o: &serde_json::Map<String, Value>) -> Option<TvScreenRect> {
    // each part: typeof number, or a string of digits, else NaN
    let part = |k: &str| -> f64 {
        match o.get(k) {
            Some(v) if tagged(v).is_none() && v.is_number() => v.as_f64().unwrap(),
            Some(Value::String(s)) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => {
                s.parse().unwrap()
            }
            Some(v) if tagged(v).is_some_and(|t| !t.is_nan()) => tagged(v).unwrap(),
            _ => f64::NAN,
        }
    };
    parse_tv_screen_rect_nums(part("x"), part("y"), part("w"), part("h"))
}

#[test]
fn parse_tv_screen_rect_cases() {
    let f = fixture();
    for c in f["parseTvScreenRect"].as_array().unwrap() {
        let input = &c["input"];
        let got = match input {
            Value::String(s) => parse_tv_screen_rect(s),
            Value::Object(o) if tagged(input).is_none() => rect_object(o),
            _ => None,
        };
        let e = &c["expect"];
        match (got, tagged(e).is_some()) {
            (None, true) => {}
            (Some(r), false) => {
                assert_eq!(
                    (r.x, r.y, r.w, r.h),
                    (num(&e["x"]), num(&e["y"]), num(&e["w"]), num(&e["h"])),
                    "{input}"
                );
            }
            (g, _) => panic!("{input}: got {g:?}, expected {e}"),
        }
    }
}

#[test]
fn tv_screen_world_rect_cases() {
    let f = fixture();
    let cases = f["tvScreenWorldRect"].as_array().unwrap();
    assert!(cases.len() > 20);
    for c in cases {
        let i = &c["input"];
        let rect = i["rect"]
            .as_object()
            .filter(|_| tagged(&i["rect"]).is_none())
            .map(|o| TvScreenRect {
                x: num(&o["x"]),
                y: num(&o["y"]),
                w: num(&o["w"]),
                h: num(&o["h"]),
            });
        let (x, y, w, h) = tv_screen_world_rect(
            num(&i["at"]["x"]),
            num(&i["at"]["y"]),
            num(&i["draw"][0]),
            num(&i["draw"][1]),
            num(&i["art"][0]),
            num(&i["art"][1]),
            rect.as_ref(),
        );
        let e = &c["expect"];
        for (g, k) in [(x, "x"), (y, "y"), (w, "w"), (h, "h")] {
            assert!(same(g, num(&e[k])), "{i}: {k} = {g}, expected {}", e[k]);
        }
    }
}

#[test]
fn keys_fit_frame_and_thin_frames() {
    let f = fixture();
    for c in f["tvScreenKey"].as_array().unwrap() {
        let i = &c["input"];
        assert_eq!(
            tv_screen_key(
                i["col"].as_i64().unwrap() as i32,
                i["row"].as_i64().unwrap() as i32
            ),
            c["expect"].as_str().unwrap()
        );
    }
    for c in f["tvScreenKeyRegex"].as_array().unwrap() {
        let s = c["input"].as_str().unwrap_or("");
        assert_eq!(is_tv_screen_key(s), c["expect"].as_bool().unwrap(), "{s:?}");
    }
    for c in f["fitFrame"].as_array().unwrap() {
        let i = &c["input"];
        let got = fit_frame(
            i["w"].as_u64().unwrap() as u32,
            i["h"].as_u64().unwrap() as u32,
        );
        assert_eq!(
            (got.0 as u64, got.1 as u64),
            (
                c["expect"]["w"].as_u64().unwrap(),
                c["expect"]["h"].as_u64().unwrap()
            ),
            "{i}"
        );
    }
    let mut thinned = 0;
    for c in f["thinFrames"].as_array().unwrap() {
        // Three cases are `{n, max}`: delays `(i * 7) % 130` with an explicit maximum.
        let (delays, max): (Vec<f64>, usize) = match c["input"].as_array() {
            Some(a) => (a.iter().map(num).collect(), MAX_FRAMES),
            None => {
                let n = c["input"]["n"].as_u64().unwrap();
                (
                    (0..n).map(|i| ((i * 7) % 130) as f64).collect(),
                    c["input"]["max"].as_u64().unwrap() as usize,
                )
            }
        };
        let (keep, out) = thin_frames_f64(&delays, max);
        let ek: Vec<u64> = c["expect"]["keep"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap())
            .collect();
        let eo: Vec<u64> = c["expect"]["delays"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap())
            .collect();
        assert_eq!(
            keep.iter().map(|&k| k as u64).collect::<Vec<_>>(),
            ek,
            "keep for {} delays",
            delays.len()
        );
        assert_eq!(
            out.iter().map(|&d| d as u64).collect::<Vec<_>>(),
            eo,
            "delays for {} delays",
            delays.len()
        );
        if delays.len() > max {
            thinned += 1;
        }
    }
    assert!(thinned > 10);
}

#[test]
fn playback_clock_follows_the_render_spec() {
    // render/tvScreens.ts: t = (now - startedAt) % total; advance while f < len-1 and t >= delays[f]
    let d = [100, 200, 300];
    assert_eq!(tv_frame_at(&d, 0.0), 0);
    assert_eq!(tv_frame_at(&d, 99.9), 0);
    assert_eq!(tv_frame_at(&d, 100.0), 1);
    assert_eq!(tv_frame_at(&d, 299.0), 1);
    assert_eq!(tv_frame_at(&d, 300.0), 2);
    assert_eq!(tv_frame_at(&d, 599.0), 2);
    assert_eq!(tv_frame_at(&d, 600.0), 0, "the loop wraps at the total");
    assert_eq!(tv_frame_at(&[500], 1234.0), 0, "one delay never advances");
    assert_eq!(tv_frame_at(&[0, 0], 5.0), 0, "a zero total never advances");
    assert_eq!(tv_frame_at(&d, -50.0), 0);
    assert_eq!(
        playback_frames(256, 96, 128, 96, 5),
        2,
        "never past the image"
    );
    assert_eq!(playback_frames(256, 96, 128, 96, 1), 1);
    assert_eq!(playback_frames(0, 0, 128, 96, 3), 1);
    assert_eq!(playback_cols(2048, 128), 16);
}

#[test]
fn upload_header_is_json_stringify_of_the_documented_object() {
    let p = PackedTv {
        png: vec![],
        frame_w: 64,
        frame_h: 48,
        delays: vec![100, 250, 10000],
    };
    assert_eq!(
        p.upload_header("abc123"),
        r#"{"ticket":"abc123","frameW":64,"frameH":48,"delays":[100,250,10000]}"#
    );
    assert_eq!(
        p.upload_header("a\"b\\c\n\u{1}"),
        r#"{"ticket":"a\"b\\c\n\u0001","frameW":64,"frameH":48,"delays":[100,250,10000]}"#
    );
    let one = PackedTv {
        png: vec![],
        frame_w: 1,
        frame_h: 1,
        delays: vec![100],
    };
    assert!(one.upload_header(&"f".repeat(64)).len() < MAX_HEADER_BYTES);
}
