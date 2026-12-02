//! JavaScript semantics the ports rely on (sharedlogic.md §3.0): `ToInt32`, `Math.round`,
//! `Number()`, `toFixed`, number-to-string, UTF-16 lengths and the `\s` / `trim` whitespace set.
//!
//! Everything here is exact for the inputs the shared modules feed it; where a rule is stated in
//! the spec the function says which.

use serde_json::Value;

/// ECMAScript `ToInt32` (used e.g. by `mask & 7`, sharedlogic.md 3.13): NaN and the infinities
/// give 0, everything else wraps modulo 2^32 to a signed value.
pub fn to_int32(x: f64) -> i32 {
    if !x.is_finite() {
        return 0;
    }
    let t = x.trunc();
    let m = t.rem_euclid(4_294_967_296.0);
    let u = m as u64 as u32;
    u as i32
}

/// ECMAScript `Math.round`: halves round towards +Infinity (`floor(x + 0.5)` without the
/// precision loss of the naive form); `-0.5` gives `-0`.
pub fn math_round(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    let f = x.floor();
    let r = if x - f >= 0.5 { f + 1.0 } else { f };
    if r == 0.0 && x < 0.0 { -0.0 } else { r }
}

/// JS truthiness of a number: `0`, `-0` and `NaN` are falsy.
pub fn num_truthy(x: f64) -> bool {
    x != 0.0 && !x.is_nan()
}

/// `Number.prototype.toString()` (ECMAScript Number::toString): the shortest digits that round
/// trip, laid out by the spec's rules: plain integers up to 1e21 (padded with zeros, not exact
/// digits), a decimal point for 1e-6 and up, an explicit exponent sign beyond (`1e+21`, `1e-7`).
pub fn number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    if x == 0.0 {
        return "0".to_owned();
    }
    let a = x.abs();
    // The shortest digit COUNT comes from the round-trip formatter; the digits themselves from the
    // exact formatter at that precision, which picks the closest value and, on an exact tie,
    // the even one: the ECMAScript rule (the shortest-digits formatter rounds a tie up instead).
    let shortest = format!("{a:e}");
    let k_digits = shortest
        .split_once('e')
        .map_or(1, |(m, _)| m.chars().filter(char::is_ascii_digit).count());
    let sci = format!("{:.*e}", k_digits - 1, a);
    let (mant, exp) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp.parse::<i32>().unwrap_or(0) + 1;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let sign = if e < 0 { '-' } else { '+' };
        if k == 1 {
            format!("{digits}e{sign}{}", e.abs())
        } else {
            format!("{}.{}e{sign}{}", &digits[..1], &digits[1..], e.abs())
        }
    };
    if x < 0.0 { format!("-{body}") } else { body }
}

/// `String(n).padStart(2, "0")` on a number.
pub fn pad2(x: f64) -> String {
    let s = number_to_string(x);
    if s.len() >= 2 { s } else { format!("0{s}") }
}

/// `Number.prototype.toFixed(digits)` exactly as V8 prints it: the exact decimal expansion of the
/// double is rounded half UP (the larger `n` on a tie), values of 1e21 and above print with
/// [`number_to_string`], and a negative value that rounds to zero keeps its minus sign.
pub fn to_fixed(x: f64, digits: u32) -> String {
    if !x.is_finite() || x.abs() >= 1e21 {
        return number_to_string(x);
    }
    let neg = x < 0.0;
    let f = digits as usize;
    // An exact expansion needs at most 1074 fractional digits; 40 extra digits past the tie
    // position settle every tie a double of ordinary magnitude can produce.
    let long = format!("{:.*}", f + 40, x.abs());
    let (int_part, frac_part) = long.split_once('.').unwrap_or((long.as_str(), ""));
    let mut digs: Vec<u8> = int_part.bytes().chain(frac_part.bytes().take(f)).collect();
    let next = frac_part.as_bytes().get(f).copied().unwrap_or(b'0');
    if next >= b'5' {
        let mut i = digs.len();
        loop {
            if i == 0 {
                digs.insert(0, b'1');
                break;
            }
            i -= 1;
            if digs[i] == b'9' {
                digs[i] = b'0';
            } else {
                digs[i] += 1;
                break;
            }
        }
    }
    let int_len = digs.len() - f;
    let mut out = String::with_capacity(digs.len() + 2);
    if neg {
        out.push('-');
    }
    out.push_str(std::str::from_utf8(&digs[..int_len]).unwrap_or("0"));
    if f > 0 {
        out.push('.');
        out.push_str(std::str::from_utf8(&digs[int_len..]).unwrap_or(""));
    }
    out
}

/// `parseInt(s, radix)` prefix parsing after a JS trim; `None` is `NaN`. Radix 0 means 10 (or 16
/// after a `0x` prefix) as in ECMAScript; radixes outside 2..=36 give `None`.
pub fn parse_int(s: &str, radix: u32) -> Option<f64> {
    let mut t = trim(s);
    let mut neg = false;
    if let Some(r) = t.strip_prefix('-') {
        neg = true;
        t = r;
    } else if let Some(r) = t.strip_prefix('+') {
        t = r;
    }
    let mut radix = radix;
    if radix == 0 {
        radix = 10;
        if t.starts_with("0x") || t.starts_with("0X") {
            t = &t[2..];
            radix = 16;
        }
    } else if radix == 16 && (t.starts_with("0x") || t.starts_with("0X")) {
        t = &t[2..];
    }
    if !(2..=36).contains(&radix) {
        return None;
    }
    let mut value = 0.0_f64;
    let mut any = false;
    for c in t.chars() {
        let Some(d) = c.to_digit(radix) else { break };
        value = value * f64::from(radix) + f64::from(d);
        any = true;
    }
    if !any {
        return None;
    }
    Some(if neg { -value } else { value })
}

/// `Number(string)` (sharedlogic.md 3.0): trims JS whitespace, `""` is 0, accepts `0x`/`0o`/`0b`
/// integers, decimal literals with exponent, and `Infinity` with an optional sign; anything else
/// is NaN.
pub fn string_to_number(s: &str) -> f64 {
    let t = trim(s);
    if t.is_empty() {
        return 0.0;
    }
    if let Some(rest) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return radix_literal(rest, 16);
    }
    if let Some(rest) = t.strip_prefix("0o").or_else(|| t.strip_prefix("0O")) {
        return radix_literal(rest, 8);
    }
    if let Some(rest) = t.strip_prefix("0b").or_else(|| t.strip_prefix("0B")) {
        return radix_literal(rest, 2);
    }
    let (neg, body) = match t.as_bytes()[0] {
        b'-' => (true, &t[1..]),
        b'+' => (false, &t[1..]),
        _ => (false, t),
    };
    if body == "Infinity" {
        return if neg {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    if !is_decimal_literal(body) {
        return f64::NAN;
    }
    match body.parse::<f64>() {
        Ok(v) => {
            if neg {
                -v
            } else {
                v
            }
        }
        Err(_) => f64::NAN,
    }
}

fn radix_literal(digits: &str, radix: u32) -> f64 {
    if digits.is_empty() {
        return f64::NAN;
    }
    let mut v = 0.0_f64;
    for c in digits.chars() {
        let Some(d) = c.to_digit(radix) else {
            return f64::NAN;
        };
        v = v * f64::from(radix) + f64::from(d);
    }
    v
}

/// `StrUnsignedDecimalLiteral` without `Infinity`: `digits [. digits?] | . digits`, then an
/// optional exponent.
fn is_decimal_literal(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i - int_start;
    let mut frac_digits = 0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let fs = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        frac_digits = i - fs;
    }
    if int_digits == 0 && frac_digits == 0 {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let es = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == es {
            return false;
        }
    }
    i == b.len()
}

/// `Number(v)` for a JSON value: numbers as is, strings by [`string_to_number`], `true` is 1,
/// `false` and `null` are 0, an empty array is 0 and every other array or object is NaN.
pub fn to_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => string_to_number(s),
        Value::Array(a) if a.is_empty() => 0.0,
        Value::Array(a) if a.len() == 1 => to_number(&a[0]),
        _ => f64::NAN,
    }
}

/// `Number.isFinite(v)`: true only for a JSON number (no coercion).
pub fn is_finite_number(v: &Value) -> bool {
    v.as_f64().is_some_and(f64::is_finite)
}

/// JS truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(num_truthy),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// Length of `s` in UTF-16 code units (`String.prototype.length`).
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Longest prefix of `s` that fits in `max` UTF-16 units. A character that would be split
/// (a surrogate pair at the boundary) is dropped whole, which is what the TS does when it then
/// removes the trailing lone high surrogate.
pub fn truncate_utf16(s: &str, max: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &s[..i];
        }
    }
    s
}

/// The ECMAScript WhiteSpace + LineTerminator set (`\s`, `String.prototype.trim`).
pub fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

/// [`is_js_whitespace`] on one UTF-16 code unit (a surrogate is never whitespace).
pub fn is_js_whitespace_unit(u: u16) -> bool {
    char::from_u32(u32::from(u)).is_some_and(is_js_whitespace)
}

/// `String.prototype.trim` with the ECMAScript set (not Rust's `char::is_whitespace`).
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// `Math.max(a, b)`: NaN if either side is NaN (Rust's `f64::max` would return the other).
pub fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// `Math.min(a, b)`: NaN if either side is NaN.
pub fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// `Math.floor(a / b)` on doubles.
pub fn floor_div(a: f64, b: f64) -> f64 {
    (a / b).floor()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn to_int32_wraps_like_js() {
        assert_eq!(to_int32(4_294_967_297.0), 1);
        assert_eq!(to_int32(-1.0), -1);
        assert_eq!(to_int32(f64::NAN), 0);
        assert_eq!(to_int32(f64::INFINITY), 0);
        assert_eq!(to_int32(2_147_483_648.0), -2_147_483_648);
        assert_eq!(to_int32(2.5), 2);
        assert_eq!(to_int32(-2.5), -2);
        assert_eq!(to_int32(15.0) & 7, 7);
    }

    #[test]
    fn math_round_halves_up() {
        assert_eq!(math_round(2.5), 3.0);
        assert_eq!(math_round(-2.5), -2.0);
        assert_eq!(math_round(100.5), 101.0);
        assert_eq!(math_round(-1.5), -1.0);
        assert!(math_round(-0.4).is_sign_negative());
        assert!(math_round(-0.5).is_sign_negative());
        assert_eq!(math_round(0.49999999999999994), 0.0);
    }

    #[test]
    fn to_fixed_matches_v8() {
        assert_eq!(to_fixed(0.25, 1), "0.3");
        assert_eq!(to_fixed(0.35, 1), "0.3");
        assert_eq!(to_fixed(1.005, 2), "1.00");
        assert_eq!(to_fixed(2.5, 0), "3");
        assert_eq!(to_fixed(-2.5, 0), "-3");
        assert_eq!(to_fixed(0.0, 1), "0.0");
        assert_eq!(to_fixed(-0.04, 1), "-0.0");
        assert_eq!(to_fixed(-0.0, 1), "0.0");
        assert_eq!(to_fixed(9.95, 1), "9.9");
        assert_eq!(to_fixed(99.96, 1), "100.0");
        assert_eq!(to_fixed(123.456, 2), "123.46");
        assert_eq!(to_fixed(f64::NAN, 1), "NaN");
        assert_eq!(to_fixed(1e21, 1), "1e+21");
        assert_eq!(to_fixed(1.45, 1), "1.4");
        assert_eq!(to_fixed(8.345, 2), "8.35");
    }

    #[test]
    fn number_conversions() {
        assert_eq!(string_to_number("  12 "), 12.0);
        assert_eq!(string_to_number(""), 0.0);
        assert_eq!(string_to_number("0x10"), 16.0);
        assert_eq!(string_to_number("1e3"), 1000.0);
        assert_eq!(string_to_number("-Infinity"), f64::NEG_INFINITY);
        assert!(string_to_number("inf").is_nan());
        assert!(string_to_number("1_0").is_nan());
        assert!(string_to_number("12px").is_nan());
        assert_eq!(string_to_number(".5"), 0.5);
        assert_eq!(string_to_number("5."), 5.0);
        assert!(string_to_number("0x").is_nan());
        assert_eq!(to_number(&json!(null)), 0.0);
        assert_eq!(to_number(&json!(true)), 1.0);
        assert!(to_number(&json!({})).is_nan());
        assert_eq!(to_number(&json!([])), 0.0);
        assert!(to_number(&json!("120.6")) > 120.0);
    }

    #[test]
    fn parse_int_prefixes() {
        assert_eq!(parse_int("42px", 10), Some(42.0));
        assert_eq!(parse_int(" -7", 10), Some(-7.0));
        assert_eq!(parse_int("0x1f", 0), Some(31.0));
        assert_eq!(parse_int("ff", 16), Some(255.0));
        assert_eq!(parse_int("zz", 10), None);
        assert_eq!(parse_int("1", 1), None);
    }

    #[test]
    fn utf16_and_trim() {
        assert_eq!(utf16_len("a😀"), 3);
        assert_eq!(truncate_utf16("ab😀", 3), "ab");
        assert_eq!(truncate_utf16("ab😀", 4), "ab😀");
        assert_eq!(trim("\u{FEFF} a \u{00A0}"), "a");
        assert_eq!(trim("\u{0085}a"), "\u{0085}a");
        assert_eq!(number_to_string(1e15), "1000000000000000");
        assert_eq!(
            number_to_string(123_456_789_012_345_678_901.0),
            "123456789012345680000"
        );
        assert_eq!(number_to_string(1e21), "1e+21");
        assert_eq!(number_to_string(1.5e-7), "1.5e-7");
        assert_eq!(number_to_string(0.000001), "0.000001");
        assert_eq!(number_to_string(-1234.5), "-1234.5");
        assert_eq!(number_to_string(0.1 + 0.2), "0.30000000000000004");
        assert_eq!(pad2(7.0), "07");
        assert_eq!(pad2(f64::NAN), "NaN");
    }
}
