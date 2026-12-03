//! JavaScript semantics the Matrix ports rely on. Copied from `native/crates/pa-shared/src/js.rs`
//! (`toFixed`, `parseInt`, number-to-string, the `trim` whitespace set),
//! `native/crates/pa-net/src/util.rs` (`encodeURIComponent`) and
//! `native/crates/pa-platform/src/notify.rs` (`slice_utf16`), so this crate depends on none of them.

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

/// `String.prototype.trim` with the ECMAScript set (not Rust's `char::is_whitespace`).
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// JavaScript's `encodeURIComponent`: everything but `A-Z a-z 0-9 - _ . ! ~ * ' ( )` is
/// percent-encoded as UTF-8 bytes, upper-case hex.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => {
                out.push(char::from(b));
            }
            _ => {
                out.push('%');
                out.push(char::from(b"0123456789ABCDEF"[usize::from(b >> 4)]));
                out.push(char::from(b"0123456789ABCDEF"[usize::from(b & 15)]));
            }
        }
    }
    out
}

/// `String(x).slice(0, max)` for a Rust string. JavaScript counts UTF-16 units and may cut a
/// surrogate pair in half; a lone surrogate cannot cross into UTF-8, where Electron's platform
/// layer turns it into U+FFFD, so a pair cut in the middle becomes one U+FFFD here.
pub fn slice_utf16(s: &str, max_units: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for c in s.chars() {
        let w = c.len_utf16();
        if used + w <= max_units {
            out.push(c);
            used += w;
        } else {
            if used < max_units {
                out.push('\u{FFFD}');
            }
            break;
        }
    }
    out
}

/// Length of `s` in UTF-16 code units (`String.prototype.length`).
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}
