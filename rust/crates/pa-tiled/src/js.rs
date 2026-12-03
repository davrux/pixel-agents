//! The handful of JavaScript semantics the TypeScript importer leans on without saying so.
//!
//! A `.tmj` is read loosely there: `Number(obj.x) || 0`, `Math.round`, `${value}` in a message,
//! `localeCompare` to sort ids. Porting the importer 1:1 means porting those, or a map that is
//! slightly off-spec would import differently on the two stacks.

use std::cmp::Ordering;

use serde_json::Value;

/// `Number(v)` — JS `ToNumber` for a JSON value, with `None` standing for `undefined`.
pub fn number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => string_to_number(s),
        // `Number([])` is 0 and `Number([x])` is `Number(String(x))`; anything else is NaN.
        Some(Value::Array(a)) => match a.as_slice() {
            [] => 0.0,
            [x] if !x.is_array() && !x.is_object() => match x {
                Value::Null => 0.0,
                Value::String(s) => string_to_number(s),
                Value::Number(_) => number(Some(x)),
                _ => f64::NAN,
            },
            _ => f64::NAN,
        },
        Some(Value::Object(_)) => f64::NAN,
    }
}

/// `Number(v) || 0`: NaN (and 0) become 0.
pub fn number_or_zero(v: Option<&Value>) -> f64 {
    let n = number(v);
    if n.is_nan() { 0.0 } else { n }
}

/// JS `StringToNumber`: trimmed, empty is 0, `0x`/`0o`/`0b` prefixes, `Infinity`, else a decimal.
fn string_to_number(s: &str) -> f64 {
    let t = s.trim_matches(is_space);
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return u128::from_str_radix(rest, radix).map(|v| v as f64).unwrap_or(f64::NAN);
        }
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // Rust accepts "inf"/"nan"/"infinity", JS does not.
    if t.bytes().any(|b| b.is_ascii_alphabetic() && b != b'e' && b != b'E') {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// JS `\s` (and what `trim` removes).
pub fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// JS truthiness of a JSON value (`None` = undefined).
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `Math.round`: halves round towards +∞ (`Math.round(-2.5)` is -2).
pub fn round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

/// A number as JS prints it (`String(n)`), for messages that quote one.
pub fn num_str(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if n == 0.0 {
        return "0".into();
    }
    let a = n.abs();
    if (1e-6..1e21).contains(&a) {
        return format!("{n}");
    }
    // Exponent form: shortest digits, `e+`/`e-` as JS writes it.
    let s = format!("{n:e}");
    match s.split_once('e') {
        Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
        _ => s,
    }
}

/// `String(v)` / `${v}` for a JSON value (`None` = undefined).
pub fn to_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => num_str(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| if x.is_null() { String::new() } else { to_string(Some(x)) })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// `n.toFixed(1)`: like `{:.1}` except that an exact tie picks the larger neighbour, as the
/// spec says, where Rust rounds a tie to even.
pub fn to_fixed1(n: f64) -> String {
    let exact = format!("{:.80}", n.abs());
    let (int, frac) = exact.split_once('.').unwrap_or((&exact, ""));
    let tie = frac.len() >= 2 && frac.as_bytes()[1] == b'5' && frac[2..].bytes().all(|b| b == b'0');
    if !tie {
        return format!("{n:.1}");
    }
    let tenths: u128 = format!("{int}{}", &frac[..1]).parse().unwrap_or(0) + 1;
    let s = format!("{}.{}", tenths / 10, tenths % 10);
    if n < 0.0 { format!("-{s}") } else { s }
}

/// `a.localeCompare(b)` under ICU's root collation, which is what Node uses for these ids:
/// punctuation and spaces before digits before letters, letters compared case-blind first and
/// lower before upper only as a tie-break. Exact for ASCII; anything else falls back to code
/// point order at the primary level.
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    fn primary(c: char) -> (u8, u32) {
        if c.is_ascii_alphabetic() {
            (3, c.to_ascii_lowercase() as u32)
        } else if c.is_ascii_digit() {
            (2, c as u32)
        } else if c.is_ascii() {
            (1, punct_rank(c))
        } else {
            (4, c as u32)
        }
    }
    let pa: Vec<_> = a.chars().map(primary).collect();
    let pb: Vec<_> = b.chars().map(primary).collect();
    match pa.cmp(&pb) {
        Ordering::Equal => {}
        o => return o,
    }
    // Tertiary: lower case sorts before upper case.
    let ta: Vec<bool> = a.chars().map(|c| c.is_ascii_uppercase()).collect();
    let tb: Vec<bool> = b.chars().map(|c| c.is_ascii_uppercase()).collect();
    ta.cmp(&tb).then_with(|| a.cmp(b))
}

/// ICU root order of the ASCII non-alphanumerics (whitespace and control first).
fn punct_rank(c: char) -> u32 {
    const ORDER: &str = "\t\n\u{0b}\u{0c}\r _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    ORDER.find(c).map(|i| i as u32).unwrap_or(200 + c as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn coercions() {
        assert!(number(None).is_nan());
        assert_eq!(number(Some(&json!(null))), 0.0);
        assert_eq!(number(Some(&json!(" 12 "))), 12.0);
        assert_eq!(number(Some(&json!(""))), 0.0);
        assert!(number(Some(&json!("abc"))).is_nan());
        assert!(number(Some(&json!("inf"))).is_nan());
        assert_eq!(number(Some(&json!(true))), 1.0);
        assert_eq!(round(-2.5), -2.0);
        assert_eq!(round(2.5), 3.0);
        assert_eq!(round(2.4), 2.0);
        assert_eq!(num_str(16.0), "16");
        assert_eq!(num_str(-0.0), "0");
        assert_eq!(num_str(0.1), "0.1");
        assert_eq!(to_string(None), "undefined");
        assert_eq!(to_fixed1(0.25), "0.3");
        assert_eq!(to_fixed1(37.0), "37.0");
        assert_eq!(to_fixed1(12.34), "12.3");
    }

    #[test]
    fn collation_puts_underscore_before_letters() {
        assert_eq!(locale_compare("CAR_RACE_29", "CARPET"), Ordering::Less);
        assert_eq!(locale_compare("COFFEE", "COFFEE_MACHINE"), Ordering::Less);
        assert_eq!(locale_compare("FLAG_1", "FLAG_2"), Ordering::Less);
        assert_eq!(locale_compare("a", "B"), Ordering::Less);
        assert_eq!(locale_compare("a", "A"), Ordering::Less);
    }
}
