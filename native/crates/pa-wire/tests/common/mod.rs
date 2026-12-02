//! Helpers shared by the fixture tests.
#![allow(dead_code, missing_docs)]

use base64::Engine;
use serde_json::Value;
use std::path::PathBuf;

pub fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

pub fn local_fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

pub fn b64(s: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .unwrap_or_else(|e| panic!("bad base64: {e}"))
}

pub fn to_b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}

pub fn load_json(path: &std::path::Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The recorder's special forms to what `pa_wire::to_json` produces: an `undefined` member is
/// absent (an undefined array element is `null`), bytes are an array of numbers, and a
/// non-finite number is `null`.
pub fn normalize(v: &Value) -> Value {
    match v {
        Value::Object(o) if o.len() == 1 && o.contains_key("$undefined") => Value::Null,
        Value::Object(o) if o.len() == 1 && o.contains_key("$bin") => {
            let bytes = b64(o["$bin"].as_str().unwrap());
            Value::Array(bytes.into_iter().map(Value::from).collect())
        }
        Value::Object(o) if o.len() == 1 && o.contains_key("$num") => match o["$num"].as_str().unwrap() {
            "-0" => Value::from(0),
            _ => Value::Null,
        },
        Value::Object(o) => Value::Object(
            o.iter()
                .filter(|(_, x)| !matches!(x, Value::Object(m) if m.len() == 1 && m.contains_key("$undefined")))
                .map(|(k, x)| (k.clone(), normalize(x)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(normalize).collect()),
        other => other.clone(),
    }
}

/// Structural equality: numbers by value within `tol`, objects regardless of member order.
pub fn json_eq(a: &Value, b: &Value, tol: f64, path: &str) -> Result<(), String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            if x == y || (x - y).abs() <= tol {
                Ok(())
            } else {
                Err(format!("{path}: {x} != {y}"))
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in x {
                match y.get(k) {
                    Some(w) => json_eq(v, w, tol, &format!("{path}.{k}"))?,
                    None => return Err(format!("{path}.{k}: missing on the right")),
                }
            }
            for k in y.keys() {
                if !x.contains_key(k) {
                    return Err(format!("{path}.{k}: missing on the left"));
                }
            }
            Ok(())
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Err(format!("{path}: length {} != {}", x.len(), y.len()));
            }
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                json_eq(p, q, tol, &format!("{path}[{i}]"))?;
            }
            Ok(())
        }
        _ if a == b => Ok(()),
        _ => Err(format!("{path}: {a} != {b}")),
    }
}

/// The JS decoder keeps `dir` as sent; pa-wire stores 0 for a value outside 0..=3 (WIRE-12).
pub fn normalise_dirs(v: &mut Value) {
    for coll in ["characters", "pets", "karts"] {
        if let Some(Value::Object(m)) = v.get_mut(coll) {
            for e in m.values_mut() {
                if let Some(d) = e.get("dir").and_then(Value::as_i64)
                    && !(0..=3).contains(&d)
                {
                    e["dir"] = Value::from(0);
                }
            }
        }
    }
}
