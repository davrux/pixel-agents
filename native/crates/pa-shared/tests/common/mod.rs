//! Helpers shared by the fixture tests: locating and decoding the recorded fixtures.
//!
//! The recorder writes JS values JSON cannot hold as `{"$undefined":true}` and
//! `{"$num":"NaN"|"Infinity"|"-Infinity"|"-0"}`. [`decode`] turns those back into something the
//! ports can be fed: an undefined object member disappears, an undefined array element is null,
//! `NaN`/`Infinity` become the strings `"NaN"`/`"Infinity"` (which `Number()` converts back to the
//! same double, so `js::to_number` sees them exactly) and `-0` becomes the number `-0.0`.
#![allow(dead_code, missing_docs)]

use serde_json::{Map, Value};
use std::path::PathBuf;

pub fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

pub fn read_text(rel: &str) -> String {
    let p = fixtures_dir().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("fixture {}: {e}", p.display()))
}

/// Reads and decodes a fixture. Lone surrogates (`text.json`) are replaced by private-use
/// markers first, see [`marker_to_unit`].
pub fn load(rel: &str) -> Value {
    let text = mark_lone_surrogates(&read_text(rel));
    let v: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("fixture {rel}: {e}"));
    decode(&v).unwrap_or(Value::Null)
}

/// Decodes the recorder's special forms; `None` is `undefined`.
pub fn decode(v: &Value) -> Option<Value> {
    match v {
        Value::Object(o) if o.len() == 1 && o.contains_key("$undefined") => None,
        Value::Object(o) if o.len() == 1 && o.contains_key("$num") => {
            Some(match o["$num"].as_str().unwrap_or("") {
                "-0" => serde_json::Number::from_f64(-0.0).map_or(Value::Null, Value::Number),
                s => Value::String(s.to_owned()),
            })
        }
        Value::Object(o) => {
            let mut m = Map::new();
            for (k, x) in o {
                if let Some(d) = decode(x) {
                    m.insert(k.clone(), d);
                }
            }
            Some(Value::Object(m))
        }
        Value::Array(a) => Some(Value::Array(
            a.iter().map(|x| decode(x).unwrap_or(Value::Null)).collect(),
        )),
        other => Some(other.clone()),
    }
}

fn hex4(b: &[u8]) -> Option<u32> {
    std::str::from_utf8(b)
        .ok()
        .and_then(|s| u32::from_str_radix(s, 16).ok())
}

/// Replaces every LONE surrogate escape (`\ud83d` not followed by a low one, or a stray low one)
/// by a private-use character `U+E000 + (unit - 0xD800)` so the text parses as JSON.
fn mark_lone_surrogates(text: &str) -> String {
    let b = text.as_bytes();
    let escape_at = |i: usize| -> Option<u32> {
        (i + 6 <= b.len() && b[i] == b'\\' && b[i + 1] == b'u')
            .then(|| hex4(&b[i + 2..i + 6]))
            .flatten()
    };
    let mut out = String::with_capacity(text.len());
    let (mut i, mut start) = (0, 0);
    while i < b.len() {
        if b[i] == b'\\' {
            match escape_at(i) {
                Some(u)
                    if (0xD800..=0xDBFF).contains(&u)
                        && escape_at(i + 6).is_some_and(|l| (0xDC00..=0xDFFF).contains(&l)) =>
                {
                    i += 12;
                }
                Some(u) if (0xD800..=0xDFFF).contains(&u) => {
                    out.push_str(&text[start..i]);
                    out.push(char::from_u32(0xE000 + (u - 0xD800)).unwrap());
                    i += 6;
                    start = i;
                }
                Some(_) => i += 6,
                None => i += 2,
            }
        } else {
            i += 1;
        }
    }
    out.push_str(&text[start..]);
    out
}

/// A string with markers as UTF-16 units (the marker is a lone surrogate again).
pub fn to_units(s: &str) -> Vec<u16> {
    let mut v = Vec::new();
    for c in s.chars() {
        let cp = c as u32;
        if (0xE000..=0xE7FF).contains(&cp) {
            v.push((cp - 0xE000 + 0xD800) as u16);
        } else {
            let mut buf = [0u16; 2];
            v.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    v
}

/// Numbers compare by `f64` value (a `5` and a `5.0` are the same JS number); everything else
/// structurally. Object key order is irrelevant.
pub fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_eq(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
        }
        _ => a == b,
    }
}

pub fn assert_json_eq(ctx: &str, got: &Value, want: &Value) {
    assert!(json_eq(got, want), "{ctx}\n  got:  {got}\n  want: {want}");
}

/// `input` of a case as a string, if it is one.
pub fn s(v: &Value) -> Option<&str> {
    v.as_str()
}

/// The elements of an array fixture family.
pub fn cases<'a>(root: &'a Value, family: &str) -> &'a Vec<Value> {
    root.get(family)
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("family {family} missing"))
}
