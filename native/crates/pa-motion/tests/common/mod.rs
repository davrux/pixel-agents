//! Helpers shared by the fixture tests. The recorders write JS values JSON cannot hold as
//! `{"$undefined":true}` and `{"$num":"NaN"|"Infinity"|"-Infinity"|"-0"}`.
#![allow(dead_code, missing_docs)]

use serde_json::Value;
use std::path::PathBuf;

/// `crates/pa-motion/tests/fixtures/<name>`.
pub fn crate_fixture(name: &str) -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let text = std::fs::read_to_string(&p).unwrap_or_else(|e| {
        panic!(
            "fixture {}: {e} (run native/oracle/pa-motion/gen.sh)",
            p.display()
        )
    });
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("fixture {name}: {e}"))
}

/// `native/fixtures/<rel>`.
pub fn shared_fixture(rel: &str) -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(rel);
    let text =
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("fixture {}: {e}", p.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("fixture {rel}: {e}"))
}

/// A number as the recorder wrote it; `None` for `undefined`.
pub fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Object(o) if o.contains_key("$undefined") => None,
        Value::Object(o) => match o.get("$num").and_then(Value::as_str) {
            Some("NaN") => Some(f64::NAN),
            Some("Infinity") => Some(f64::INFINITY),
            Some("-Infinity") => Some(f64::NEG_INFINITY),
            Some("-0") => Some(-0.0),
            _ => None,
        },
        _ => None,
    }
}

pub fn f(v: &Value) -> f64 {
    num(v).unwrap_or_else(|| panic!("not a number: {v}"))
}

/// Same number: both NaN, or equal, or within `tol` absolute.
pub fn close(a: f64, b: f64, tol: f64) -> bool {
    (a.is_nan() && b.is_nan()) || a == b || (a - b).abs() <= tol
}
