//! Differential property tests against the TypeScript original (acceptance: no mismatch in 10 000
//! random cases per function).
//!
//! `native/oracle/pa-shared/sidecar.mts` is one long-lived Node process that answers a request per
//! line by calling the REAL `shared/src` function (or the JavaScript builtin the port claims to
//! reproduce). Run it with `native/oracle/pa-shared/diff.sh`, or
//! `cargo test -p pa-shared --features oracle --test oracle_diff`. `PROPTEST_CASES` overrides the
//! 10 000.
#![cfg(feature = "oracle")]
#![allow(missing_docs)]

mod common;

use common::json_eq;
use pa_shared::layout::{cell_orientation, quarter_turns_of, turn_facing, turned_extent};
use pa_shared::spec::{self, CharacterSpec};
use pa_shared::{arcade, js, names, pose, race, warp, worktime};
use proptest::prelude::*;
use serde_json::{Map, Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, OnceLock};

struct Sidecar {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

fn sidecar() -> &'static Mutex<Sidecar> {
    static S: OnceLock<Mutex<Sidecar>> = OnceLock::new();
    S.get_or_init(|| {
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../oracle/pa-shared/sidecar.sh");
        let mut child = Command::new(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start the Node sidecar (needs node and server/node_modules)");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Mutex::new(Sidecar {
            _child: child,
            stdin,
            stdout,
        })
    })
}

/// Calls the TS; `Err` is the message of an exception the TS threw.
fn ts(f: &str, args: Value) -> Result<Value, String> {
    let mut s = sidecar().lock().unwrap_or_else(|e| e.into_inner());
    // Node's readline also splits on U+2028 and U+2029, which JSON allows raw inside a string.
    let line = json!({"fn": f, "args": args})
        .to_string()
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    writeln!(s.stdin, "{line}").expect("write to sidecar");
    s.stdin.flush().expect("flush");
    let mut reply = String::new();
    s.stdout.read_line(&mut reply).expect("read from sidecar");
    let v: Value =
        serde_json::from_str(&reply).unwrap_or_else(|e| panic!("sidecar said {reply:?}: {e}"));
    match v.get("throws") {
        Some(t) => Err(t.as_str().unwrap_or("?").to_owned()),
        None => Ok(undecode(&v["ok"])),
    }
}

/// `{"$num": ..}` and `{"$undefined": true}` back to what the ports compare: NaN/Infinity as the
/// strings `Number()` turns back into the same double, undefined as an absent member.
fn undecode(v: &Value) -> Value {
    common::decode(v).unwrap_or(Value::Null)
}

/// A double as a request argument.
fn num(x: f64) -> Value {
    if x.is_nan() {
        json!({"$num": "NaN"})
    } else if x == f64::INFINITY {
        json!({"$num": "Infinity"})
    } else if x == f64::NEG_INFINITY {
        json!({"$num": "-Infinity"})
    } else if x == 0.0 && x.is_sign_negative() {
        json!({"$num": "-0"})
    } else {
        json!(x)
    }
}

/// A reply that is a number (possibly NaN or an infinity) as an `f64`.
fn as_f64(v: &Value) -> f64 {
    js::to_number(v)
}

fn same_f64(a: f64, b: f64) -> bool {
    (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
}

/// The one documented tolerance: `turnedExtent` of an oblique angle goes through `cos`/`sin`, and
/// V8's fdlibm and the system libm can differ in the last bit. `Math.round` hides that for every
/// realistic size (a piece is at most a few thousand px, and those compare EXACTLY); only at sizes
/// beyond 1e9 px, which no map can hold, is a relative 1e-12 allowed.
fn close_ext(a: f64, b: f64) -> bool {
    if same_f64(a, b) {
        return true;
    }
    a.is_finite()
        && b.is_finite()
        && a.abs().max(b.abs()) >= 1e9
        && (a - b).abs() <= 1e-12 * a.abs().max(b.abs())
}

fn cases() -> u32 {
    std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10_000)
}

fn cfg() -> ProptestConfig {
    ProptestConfig {
        cases: cases(),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// Doubles that matter: integers, halves and quarters (rounding ties), arbitrary bit patterns and
/// the special values.
fn wild() -> impl Strategy<Value = f64> {
    prop_oneof![
        3 => (-2000i64..2000).prop_map(|i| i as f64),
        3 => (-4000i64..4000, 0u32..6).prop_map(|(i, k)| i as f64 / f64::from(1u32 << k)),
        2 => any::<f64>(),
        1 => prop::sample::select(vec![f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0, 0.0, 1e21, -1e21, 1e-7, 0.5, -0.5, 2147483648.0, 4294967296.0, 9007199254740992.0]),
    ]
}

fn opt_wild() -> impl Strategy<Value = Option<f64>> {
    prop_oneof![1 => Just(None), 5 => wild().prop_map(Some)]
}

fn opt_num(v: Option<f64>) -> Value {
    v.map_or_else(|| json!({"$undefined": true}), num)
}

const WS: &[char] = &[
    ' ', '\t', '\n', '\u{0B}', '\u{0C}', '\r', '\u{A0}', '\u{1680}', '\u{2000}', '\u{200A}',
    '\u{2028}', '\u{2029}', '\u{202F}', '\u{205F}', '\u{3000}', '\u{FEFF}', '\u{85}',
];

fn text() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            4 => prop::sample::select(vec!['a', 'b', 'Z', '0', '9', '-', '_', '!', 'x', 'A']),
            3 => prop::sample::select(WS.to_vec()),
            1 => prop::sample::select(vec!['😀', 'é', 'Ä', '\u{307}', '\u{130}', '\u{212A}', '中', '\u{1F468}', '\u{200D}']),
        ],
        0..70,
    )
    .prop_map(|v| v.into_iter().collect())
}

fn numeric_text() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop::sample::select(
            "0123456789.eE+-xXabcdefInfity \t\n_ob"
                .chars()
                .collect::<Vec<_>>(),
        ),
        0..9,
    )
    .prop_map(|v| v.into_iter().collect())
}

macro_rules! diff {
    ($name:ident, $strat:expr, |$($arg:pat_param),+| $body:block) => {
        proptest! {
            #![proptest_config(cfg())]
            #[test]
            fn $name($($arg in $strat),+) $body
        }
    };
}

proptest! {
    #![proptest_config(cfg())]

    // ---- JavaScript builtins ----------------------------------------------------------------

    #[test]
    fn js_to_fixed(x in prop_oneof![wild().prop_filter("range", |x| x.is_nan() || x.abs() < 1e25),
                                    (-100_000i64..100_000, 0u32..8).prop_map(|(i, k)| i as f64 / f64::from(1u32 << k)),
                                    (-100_000i64..100_000).prop_map(|i| i as f64 / 100.0)], d in 0u32..9) {
        let want = ts("toFixed", json!([num(x), d])).unwrap();
        prop_assert_eq!(js::to_fixed(x, d), want.as_str().unwrap(), "toFixed({}, {})", x, d);
    }

    #[test]
    fn js_math_round(x in wild()) {
        let want = as_f64(&ts("mathRound", json!([num(x)])).unwrap());
        prop_assert!(same_f64(js::math_round(x), want), "Math.round({x}): {} vs {want}", js::math_round(x));
    }

    #[test]
    fn js_to_int32(x in wild()) {
        let want = as_f64(&ts("toInt32", json!([num(x)])).unwrap());
        prop_assert_eq!(f64::from(js::to_int32(x)), want, "{} | 0", x);
    }

    #[test]
    fn js_number_of_string(s in numeric_text()) {
        let want = as_f64(&ts("number", json!([s])).unwrap());
        prop_assert!(same_f64(js::string_to_number(&s), want), "Number({s:?}): {} vs {want}", js::string_to_number(&s));
    }

    #[test]
    fn js_number_to_string(x in wild()) {
        let want = ts("numberToString", json!([num(x)])).unwrap();
        prop_assert_eq!(js::number_to_string(x), want.as_str().unwrap(), "String({})", x);
    }

    #[test]
    fn js_trim(s in text()) {
        let want = ts("trim", json!([s.clone()])).unwrap();
        prop_assert_eq!(js::trim(&s), want.as_str().unwrap());
    }

    // ---- protocol.ts -------------------------------------------------------------------------

    #[test]
    fn clean_name(s in text(), max in 0usize..40) {
        let want = ts("cleanName", json!([s.clone(), max])).unwrap();
        prop_assert_eq!(names::clean_name(&s, max), want.as_str().unwrap(), "cleanName({:?}, {})", s, max);
    }

    #[test]
    fn meeting_slug(s in prop_oneof![1 => Just(None), 6 => text().prop_map(Some)]) {
        let arg = s.clone().map_or_else(|| json!({"$undefined": true}), Value::from);
        let want = ts("meetingSlug", json!([arg])).unwrap();
        prop_assert_eq!(names::meeting_slug(s.as_deref()), want.as_str().unwrap(), "meetingSlug({:?})", s);
    }

    #[test]
    fn conference_key_and_label(s in prop_oneof![1 => Just(None), 6 => text().prop_map(Some)], c in -5i32..300, r in -5i32..300) {
        let arg = s.clone().map_or_else(|| json!({"$undefined": true}), Value::from);
        let k = ts("conferenceKey", json!([arg.clone(), c, r])).unwrap();
        prop_assert_eq!(names::conference_key(s.as_deref(), c, r), k.as_str().unwrap());
        let l = ts("conferenceLabel", json!([arg, c, r])).unwrap();
        prop_assert_eq!(names::conference_label(s.as_deref(), c, r), l.as_str().unwrap());
    }

    // ---- timetracking / race ------------------------------------------------------------------

    #[test]
    fn format_worked_time(ms in wild()) {
        let want = ts("formatWorkedTime", json!([num(ms)])).unwrap();
        prop_assert_eq!(worktime::format_worked_time(ms), want.as_str().unwrap(), "formatWorkedTime({})", ms);
    }

    #[test]
    fn race_clock(ms in prop_oneof![wild(), (0u64..4_000_000).prop_map(|v| v as f64)]) {
        let want = ts("raceClock", json!([num(ms)])).unwrap();
        prop_assert_eq!(race::race_clock(ms), want.as_str().unwrap(), "raceClock({})", ms);
    }

    #[test]
    fn points_for(p in wild()) {
        let want = as_f64(&ts("pointsFor", json!([num(p)])).unwrap());
        prop_assert_eq!(f64::from(race::points_for(p)), want, "pointsFor({})", p);
    }

    // ---- orientation --------------------------------------------------------------------------

    #[test]
    fn orientation_cell(b in wild()) {
        let want = ts("cellOrientation", json!([num(b)])).unwrap();
        let o = cell_orientation(b);
        let got = json!({"flipX": o.flip_x, "flipY": o.flip_y, "angle": o.angle});
        prop_assert!(json_eq(&got, &want), "cellOrientation({b}): {got} vs {want}");
    }

    #[test]
    fn orientation_quarter_turns(a in opt_wild()) {
        let want = ts("quarterTurnsOf", json!([opt_num(a)])).unwrap();
        prop_assert_eq!(quarter_turns_of(a).map(u64::from), want.as_u64(), "quarterTurnsOf({:?})", a);
    }

    #[test]
    fn orientation_turned_extent(
        w in prop_oneof![(1u32..140).prop_map(f64::from), wild()],
        h in prop_oneof![(1u32..140).prop_map(f64::from), wild()],
        a in prop_oneof![opt_wild(), (-72i32..72).prop_map(|k| Some(f64::from(k) * 5.0))],
    ) {
        let want = ts("turnedExtent", json!([num(w), num(h), opt_num(a)])).unwrap();
        let (gw, gh) = turned_extent(w, h, a);
        prop_assert!(close_ext(gw, as_f64(&want["w"])) && close_ext(gh, as_f64(&want["h"])),
                     "turnedExtent({w}, {h}, {a:?}): ({gw}, {gh}) vs {want}");
    }

    #[test]
    fn orientation_turn_facing(d in -2i32..7, a in prop_oneof![opt_wild(), (-8i32..8).prop_map(|k| Some(f64::from(k) * 90.0))]) {
        let want = as_f64(&ts("turnFacing", json!([d, opt_num(a)])).unwrap());
        prop_assert_eq!(f64::from(turn_facing(d, a)), want, "turnFacing({}, {:?})", d, a);
    }

    // ---- warp ------------------------------------------------------------------------------------

    #[test]
    fn warp_matrix_rain_dim(id in prop_oneof![(0u32..300).prop_map(f64::from), (0u32..=u32::MAX).prop_map(f64::from), Just(-1.0)],
                            t in prop_oneof![(0i64..12_000).prop_map(|v| v as f64 / 1000.0), wild()]) {
        let want = as_f64(&ts("matrixRainDim", json!([num(id), num(t)])).unwrap());
        prop_assert_eq!(warp::matrix_rain_dim(id, t), want, "matrixRainDim({}, {})", id, t);
    }

    #[test]
    fn warp_style_ids(id in prop_oneof![prop::sample::select(vec!["matrix", "beam", "phoenix", "implode", "smoke", "fold", "", "MATRIX", "zzz"]).prop_map(str::to_owned), text()]) {
        let want = ts("warpStyle", json!([id.clone()])).unwrap();
        prop_assert_eq!(warp::warp_style(&id).id, want["id"].as_str().unwrap());
        let is = ts("isWarpStyleId", json!([id.clone()])).unwrap();
        prop_assert_eq!(warp::is_warp_style_id(&id), is.as_bool().unwrap());
    }
}

// ---- JSON-shaped inputs ---------------------------------------------------------------------------

fn junk_scalar() -> impl Strategy<Value = Value> {
    prop_oneof![
        3 => (-80i64..400).prop_map(Value::from),
        2 => (-4000i64..4000, 0u32..4).prop_map(|(i, k)| json!(i as f64 / f64::from(1u32 << k))),
        2 => prop::sample::select(vec!["16", "32.5", "x", "", " 7 ", "1e3", "0x10", "NaN", "Infinity", "-0", "pingpong", "loop", "walk", "typing", "coffee"]).prop_map(Value::from),
        1 => Just(Value::Null),
        1 => any::<bool>().prop_map(Value::from),
        1 => Just(json!({})),
        1 => Just(json!([])),
    ]
}

fn track_like() -> impl Strategy<Value = Value> {
    (
        prop::option::of(prop_oneof![
            prop::sample::select(vec![
                "walk", "typing", "reading", "coffee", "sit", "idle", "talk", " walk ", "", "x"
            ])
            .prop_map(Value::from),
            junk_scalar()
        ]),
        prop::option::of(prop_oneof![(0i64..70).prop_map(Value::from), junk_scalar()]),
        prop::option::of(prop_oneof![
            prop::sample::select(vec!["loop", "pingpong", "PINGPONG"]).prop_map(Value::from),
            junk_scalar()
        ]),
    )
        .prop_map(|(n, f, p)| {
            let mut m = Map::new();
            for (k, v) in [("name", n), ("frames", f), ("play", p)] {
                if let Some(v) = v {
                    m.insert(k.to_owned(), v);
                }
            }
            Value::Object(m)
        })
}

fn spec_like() -> impl Strategy<Value = Value> {
    let frame = prop::option::of(
        (
            prop::option::of(junk_scalar()),
            prop::option::of(junk_scalar()),
        )
            .prop_map(|(w, h)| {
                let mut m = Map::new();
                if let Some(w) = w {
                    m.insert("w".into(), w);
                }
                if let Some(h) = h {
                    m.insert("h".into(), h);
                }
                Value::Object(m)
            }),
    );
    let tracks = prop::option::of(prop_oneof![
        prop::collection::vec(prop_oneof![4 => track_like(), 1 => junk_scalar()], 0..6)
            .prop_map(Value::Array),
        junk_scalar(),
    ]);
    prop_oneof![
        1 => junk_scalar(),
        8 => (frame, tracks).prop_map(|(f, t)| {
            let mut m = Map::new();
            if let Some(f) = f {
                m.insert("frame".into(), f);
            }
            if let Some(t) = t {
                m.insert("tracks".into(), t);
            }
            Value::Object(m)
        }),
    ]
}

fn pet_config_like() -> impl Strategy<Value = Value> {
    let secs = prop::option::of(prop_oneof![
        (0i64..4000).prop_map(Value::from),
        junk_scalar()
    ]);
    let behaviors = prop::option::of(prop_oneof![
        prop::collection::vec(
            (
                prop::sample::select(vec![
                    "rest",
                    "chase",
                    "flee",
                    "feedDrink",
                    "talk",
                    "chaseCats",
                    "fleeDogs",
                    "drink"
                ]),
                junk_scalar()
            ),
            0..6
        )
        .prop_map(|kv| Value::Object(kv.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())),
        junk_scalar(),
    ]);
    prop_oneof![
        1 => junk_scalar(),
        8 => (secs.clone(), secs, prop::option::of(junk_scalar()), prop::option::of(junk_scalar()), behaviors).prop_map(|(a, b, c, d, e)| {
            let mut m = Map::new();
            for (k, v) in [("minSec", a), ("maxSec", b), ("maxConcurrent", c), ("active", d), ("behaviors", e)] {
                if let Some(v) = v {
                    m.insert(k.to_owned(), v);
                }
            }
            Value::Object(m)
        }),
    ]
}

diff!(resolve_character_spec, spec_like(), |input| {
    let want = ts("resolveCharacterSpec", json!([input.clone()])).unwrap();
    let got = spec::resolve_character_spec(Some(&input)).to_json();
    prop_assert!(
        json_eq(&got, &want),
        "resolveCharacterSpec({input}): {got} vs {want}"
    );
});

diff!(resolve_pet_config, pet_config_like(), |input| {
    let want = ts("resolvePetConfig", json!([input.clone()])).unwrap();
    let got = spec::resolve_pet_config(Some(&input)).to_json();
    prop_assert!(
        json_eq(&got, &want),
        "resolvePetConfig({input}): {got} vs {want}"
    );
});

fn wire_spec() -> impl Strategy<Value = Value> {
    let track = (prop::sample::select(vec!["walk", "typing", "reading", "coffee", "sit", "idle", "talk", "drink"]), 1u32..7, any::<bool>())
        .prop_map(|(n, f, pp)| json!({"name": n, "frames": f, "play": if pp { "pingpong" } else { "loop" }}));
    prop::collection::vec(track, 0..6)
        .prop_map(|t| json!({"frame": {"w": 16, "h": 32}, "tracks": t}))
}

const POSES: &[&str] = &[
    "idle", "walk", "typing", "reading", "coffee", "drink", "sit", "feed", "talk", "sleep",
    "scuffle", "win", "lose", "unknown", "",
];

proptest! {
    #![proptest_config(cfg())]

    #[test]
    fn pose_frame_and_playback(spec in wire_spec(), p in prop::sample::select(POSES.to_vec()),
                               frame in prop_oneof![-40i64..60, any::<i32>().prop_map(i64::from), Just(9_007_199_254_740_991i64)],
                               avail in 0u32..12) {
        let s = CharacterSpec::from_wire(&spec).unwrap();
        let want = ts("poseFrame", json!([spec.clone(), p, frame as f64, avail])).unwrap();
        let got = pose::pose_frame(Some(&s), p, frame, avail);
        prop_assert_eq!((u64::from(got.col), got.synth_sit), (want["col"].as_u64().unwrap(), want["synthSit"].as_bool().unwrap()),
                        "poseFrame({}, {:?}, {}, {})", spec, p, frame, avail);
        let len = ts("posePlaybackLength", json!([spec.clone(), p, avail])).unwrap();
        prop_assert_eq!(u64::from(pose::pose_playback_length(Some(&s), p, avail)), len.as_u64().unwrap());
        let stand = ts("standColumn", json!([spec])).unwrap();
        prop_assert_eq!(u64::from(pose::stand_column(&s)), stand.as_u64().unwrap());
    }

    #[test]
    fn pose_chain(p in prop_oneof![prop::sample::select(POSES.to_vec()).prop_map(str::to_owned), text()]) {
        let want = ts("poseChain", json!([p.clone()])).unwrap();
        let want: Vec<&str> = want.as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        prop_assert_eq!(pose::pose_chain(&p), want);
    }
}

fn catalog_like() -> impl Strategy<Value = Value> {
    let entry = (
        prop::option::of(prop_oneof![
            prop::sample::select(vec!["a", "b", " a ", "", "c"]).prop_map(Value::from),
            junk_scalar()
        ]),
        prop::option::of(prop_oneof![
            prop::sample::select(vec!["jsdos", "emulatorjs", "x"]).prop_map(Value::from),
            junk_scalar()
        ]),
        prop::option::of(prop_oneof![
            prop::sample::select(vec!["f.zip", " ", ""]).prop_map(Value::from),
            junk_scalar()
        ]),
        prop::option::of(junk_scalar()),
        prop::option::of(junk_scalar()),
        prop::option::of(prop_oneof![
            (-3i64..9).prop_map(Value::from),
            (0i64..40).prop_map(|v| json!(v as f64 / 7.0)),
            junk_scalar()
        ]),
        prop::option::of(junk_scalar()),
    )
        .prop_map(|(id, emu, file, title, mp, max, version)| {
            let mut m = Map::new();
            for (k, v) in [
                ("id", id),
                ("emulator", emu),
                ("file", file),
                ("title", title),
                ("multiplayer", mp),
                ("maxPlayers", max),
                ("version", version),
            ] {
                if let Some(v) = v {
                    m.insert(k.to_owned(), v);
                }
            }
            Value::Object(m)
        });
    prop_oneof![
        1 => junk_scalar(),
        8 => prop::collection::vec(prop_oneof![5 => entry, 1 => junk_scalar()], 0..5).prop_map(Value::Array),
    ]
}

diff!(parse_arcade_catalog, catalog_like(), |input| {
    let want = ts("parseArcadeCatalog", json!([input.clone()])).unwrap();
    let got: Vec<Value> = arcade::parse_catalog(&input)
        .into_iter()
        .map(|g| {
            let mut o = json!({"id": g.id, "title": g.title, "blurb": g.blurb, "emulator": g.emulator.as_str(), "file": g.file, "multiplayer": g.multiplayer, "maxPlayers": g.max_players});
            if let Some(v) = g.version {
                o["version"] = v.into();
            }
            if let Some(v) = g.core {
                o["core"] = v.into();
            }
            o
        })
        .collect();
    prop_assert!(
        json_eq(&Value::Array(got.clone()), &want),
        "parseArcadeCatalog({input}): {} vs {want}",
        Value::Array(got)
    );
});
