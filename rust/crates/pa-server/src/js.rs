//! JavaScript's coercions, for reading a client payload exactly as the TypeScript handlers did:
//! `Number(x)`, `Math.floor`, `Number.isInteger`, `!!x`, `typeof x === 'string'`. Every payload
//! is untrusted (AGENTS.md invariant 7); these only decide what a value MEANS, the handlers then
//! validate it.

use serde_json::Value;

/// `Number(v)` (`undefined` → NaN, `null` → 0, booleans → 0/1, strings parsed, objects NaN).
pub fn number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => {
            if s.trim().is_empty() {
                0.0
            } else {
                pa_sim::protocol::js_number(s)
            }
        }
        Some(Value::Array(a)) if a.is_empty() => 0.0,
        Some(Value::Array(a)) if a.len() == 1 => number(a.first()),
        Some(_) => f64::NAN,
    }
}

/// `Math.floor(Number(msg[key]))`, when that is an integer that fits an `i32`.
pub fn int_field(msg: &Value, key: &str) -> Option<i32> {
    let n = number(msg.get(key)).floor();
    (n.is_finite() && n >= f64::from(i32::MIN) && n <= f64::from(i32::MAX)).then_some(n as i32)
}

/// `Number.isInteger(msg[key])` on the raw value (no string coercion), as an `i32`.
pub fn strict_int(msg: &Value, key: &str) -> Option<i32> {
    let n = msg.get(key)?.as_f64()?;
    (n.fract() == 0.0 && n >= f64::from(i32::MIN) && n <= f64::from(i32::MAX)).then_some(n as i32)
}

/// `!!msg[key]`.
pub fn truthy(msg: &Value, key: &str) -> bool {
    match msg.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `typeof msg[key] === 'string' ? msg[key] : None`.
pub fn str_field<'a>(msg: &'a Value, key: &str) -> Option<&'a str> {
    msg.get(key).and_then(Value::as_str)
}

/// `String(v ?? '')`.
pub fn string_of(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(other) => other.to_string(),
    }
}

/// `text.replace(/\s+/g, ' ').trim().slice(0, n)` (UTF-16 units, never half a character).
pub fn collapse_trim(text: &str, max: usize) -> String {
    pa_api::text::clean_name(text, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn coercions_like_javascript() {
        let m = json!({ "a": "3.7", "b": 2.2, "c": null, "d": "x", "e": true, "f": [] });
        assert_eq!(int_field(&m, "a"), Some(3));
        assert_eq!(int_field(&m, "b"), Some(2));
        assert_eq!(int_field(&m, "c"), Some(0));
        assert_eq!(int_field(&m, "d"), None);
        assert_eq!(int_field(&m, "missing"), None);
        assert_eq!(int_field(&m, "e"), Some(1));
        assert_eq!(int_field(&m, "f"), Some(0));
        assert_eq!(strict_int(&m, "a"), None);
        assert!(truthy(&m, "e") && !truthy(&m, "c") && truthy(&m, "f"));
        assert_eq!(collapse_trim("  a \n b  ", 200), "a b");
    }
}
