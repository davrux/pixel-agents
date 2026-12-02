//! The ROOM_DATA payload codec (wire.md §3.8), written here rather than taken from rmpv's
//! reader/writer for two reasons: the writer has to match **msgpackr** byte for byte (every map is
//! a `map16`, integers outside the 32-bit ranges become `float64`, an integral double inside
//! them becomes an integer), and the reader is fed by a network peer, so every declared length is
//! checked against what is left before anything is allocated.
//!
//! Values are [`rmpv::Value`]; that is the type pa-wire's public API names.

use crate::prim::{Eof, Reader};
use rmpv::Value;

/// Deepest nesting a decoded payload may have.
const MAX_DEPTH: usize = 64;

/// A payload that could not be read as one msgpack value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MsgpackError {
    /// The input ended inside a value.
    #[error("truncated msgpack value")]
    Truncated,
    /// The reserved byte `0xC1`.
    #[error("invalid msgpack type byte 0xC1")]
    Invalid,
    /// Nesting beyond the depth limit.
    #[error("msgpack nesting too deep")]
    TooDeep,
    /// Bytes left over after the one value (msgpackr `unpack` throws on this).
    #[error("trailing bytes after the msgpack value")]
    Trailing,
}

impl From<Eof> for MsgpackError {
    fn from(_: Eof) -> Self {
        MsgpackError::Truncated
    }
}

/// Reads exactly one value; trailing bytes are an error (as in msgpackr's `unpack`).
pub fn unpack(bytes: &[u8]) -> Result<Value, MsgpackError> {
    let mut r = Reader::new(bytes);
    let v = read(&mut r, 0)?;
    if r.remaining() != 0 {
        return Err(MsgpackError::Trailing);
    }
    Ok(v)
}

fn be<const N: usize>(r: &mut Reader<'_>) -> Result<[u8; N], Eof> {
    let s = r.take(N)?;
    let mut a = [0u8; N];
    a.copy_from_slice(s);
    Ok(a)
}

fn text(bytes: &[u8]) -> Value {
    Value::from(String::from_utf8_lossy(bytes).into_owned())
}

fn read_array(r: &mut Reader<'_>, n: usize, depth: usize) -> Result<Value, MsgpackError> {
    // Every element takes at least one byte: a larger count is a lie, not an allocation.
    if n > r.remaining() {
        return Err(MsgpackError::Truncated);
    }
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        v.push(read(r, depth + 1)?);
    }
    Ok(Value::Array(v))
}

fn read_map(r: &mut Reader<'_>, n: usize, depth: usize) -> Result<Value, MsgpackError> {
    if n.saturating_mul(2) > r.remaining() {
        return Err(MsgpackError::Truncated);
    }
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        let k = read(r, depth + 1)?;
        let x = read(r, depth + 1)?;
        v.push((k, x));
    }
    Ok(Value::Map(v))
}

fn read_ext(r: &mut Reader<'_>, len: usize) -> Result<Value, MsgpackError> {
    let ty = r.i8()?;
    Ok(Value::Ext(ty, r.take(len)?.to_vec()))
}

fn read(r: &mut Reader<'_>, depth: usize) -> Result<Value, MsgpackError> {
    if depth > MAX_DEPTH {
        return Err(MsgpackError::TooDeep);
    }
    let b = r.u8()?;
    Ok(match b {
        0x00..=0x7F => Value::from(i64::from(b)),
        0x80..=0x8F => return read_map(r, usize::from(b & 0x0F), depth),
        0x90..=0x9F => return read_array(r, usize::from(b & 0x0F), depth),
        0xA0..=0xBF => {
            let n = usize::from(b & 0x1F);
            text(r.take(n)?)
        }
        0xC0 => Value::Nil,
        0xC1 => return Err(MsgpackError::Invalid),
        0xC2 => Value::Boolean(false),
        0xC3 => Value::Boolean(true),
        0xC4 => {
            let n = usize::from(r.u8()?);
            Value::Binary(r.take(n)?.to_vec())
        }
        0xC5 => {
            let n = usize::from(u16::from_be_bytes(be(r)?));
            Value::Binary(r.take(n)?.to_vec())
        }
        0xC6 => {
            let n = u32::from_be_bytes(be(r)?) as usize;
            Value::Binary(r.take(n)?.to_vec())
        }
        0xC7 => {
            let n = usize::from(r.u8()?);
            return read_ext(r, n);
        }
        0xC8 => {
            let n = usize::from(u16::from_be_bytes(be(r)?));
            return read_ext(r, n);
        }
        0xC9 => {
            let n = u32::from_be_bytes(be(r)?) as usize;
            return read_ext(r, n);
        }
        0xCA => Value::F32(f32::from_be_bytes(be(r)?)),
        0xCB => Value::F64(f64::from_be_bytes(be(r)?)),
        0xCC => Value::from(u64::from(r.u8()?)),
        0xCD => Value::from(u64::from(u16::from_be_bytes(be(r)?))),
        0xCE => Value::from(u64::from(u32::from_be_bytes(be(r)?))),
        0xCF => Value::from(u64::from_be_bytes(be(r)?)),
        0xD0 => Value::from(i64::from(r.i8()?)),
        0xD1 => Value::from(i64::from(i16::from_be_bytes(be(r)?))),
        0xD2 => Value::from(i64::from(i32::from_be_bytes(be(r)?))),
        0xD3 => Value::from(i64::from_be_bytes(be(r)?)),
        0xD4 => return read_ext(r, 1),
        0xD5 => return read_ext(r, 2),
        0xD6 => return read_ext(r, 4),
        0xD7 => return read_ext(r, 8),
        0xD8 => return read_ext(r, 16),
        0xD9 => {
            let n = usize::from(r.u8()?);
            text(r.take(n)?)
        }
        0xDA => {
            let n = usize::from(u16::from_be_bytes(be(r)?));
            text(r.take(n)?)
        }
        0xDB => {
            let n = u32::from_be_bytes(be(r)?) as usize;
            text(r.take(n)?)
        }
        0xDC => {
            let n = usize::from(u16::from_be_bytes(be(r)?));
            return read_array(r, n, depth);
        }
        0xDD => {
            let n = u32::from_be_bytes(be(r)?) as usize;
            return read_array(r, n, depth);
        }
        0xDE => {
            let n = usize::from(u16::from_be_bytes(be(r)?));
            return read_map(r, n, depth);
        }
        0xDF => {
            let n = u32::from_be_bytes(be(r)?) as usize;
            return read_map(r, n, depth);
        }
        0xE0..=0xFF => Value::from(i64::from(b as i8)),
    })
}

/// Serialises a value the way msgpackr (`new Packr({useRecords:false})`) does.
pub fn pack(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write(&mut out, v);
    out
}

/// Appends an integer in the smallest standard form, or as a `float64` outside
/// `[-2^31, 2^32 - 1]` (msgpackr never writes a 64-bit integer).
fn write_int(out: &mut Vec<u8>, n: i128) {
    if (0..=0x7F).contains(&n) {
        out.push(n as u8);
    } else if (0x80..=0xFF).contains(&n) {
        out.extend_from_slice(&[0xCC, n as u8]);
    } else if (0x100..=0xFFFF).contains(&n) {
        out.push(0xCD);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else if (0x1_0000..=i128::from(u32::MAX)).contains(&n) {
        out.push(0xCE);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    } else if (-32..0).contains(&n) {
        out.push(n as i8 as u8);
    } else if (-128..-32).contains(&n) {
        out.extend_from_slice(&[0xD0, n as i8 as u8]);
    } else if (-32768..-128).contains(&n) {
        out.push(0xD1);
        out.extend_from_slice(&(n as i16).to_be_bytes());
    } else if (i128::from(i32::MIN)..-32768).contains(&n) {
        out.push(0xD2);
        out.extend_from_slice(&(n as i32).to_be_bytes());
    } else {
        out.push(0xCB);
        out.extend_from_slice(&(n as f64).to_be_bytes());
    }
}

fn write_f64(out: &mut Vec<u8>, f: f64) {
    // An integral double inside the 32-bit ranges is an integer (`-0` is `00`).
    if f.is_finite() && f.fract() == 0.0 && f >= f64::from(i32::MIN) && f <= f64::from(u32::MAX) {
        write_int(out, f as i128);
    } else {
        out.push(0xCB);
        out.extend_from_slice(&f.to_be_bytes());
    }
}

fn write_len(out: &mut Vec<u8>, n: usize, fix: Option<(usize, u8)>, codes: [u8; 3]) {
    // `codes` are the 8/16/32-bit length forms; a code of 0 means that form does not exist.
    if let Some((limit, base)) = fix
        && n < limit
    {
        out.push(base | n as u8);
        return;
    }
    if codes[0] != 0 && n < 0x100 {
        out.extend_from_slice(&[codes[0], n as u8]);
    } else if n < 0x1_0000 {
        out.push(codes[1]);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        out.push(codes[2]);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    }
}

fn write(out: &mut Vec<u8>, v: &Value) {
    match v {
        Value::Nil => out.push(0xC0),
        Value::Boolean(false) => out.push(0xC2),
        Value::Boolean(true) => out.push(0xC3),
        Value::Integer(i) => match (i.as_i64(), i.as_u64()) {
            (Some(n), _) => write_int(out, i128::from(n)),
            (None, Some(n)) => write_int(out, i128::from(n)),
            _ => out.push(0xC0),
        },
        Value::F32(f) => write_f64(out, f64::from(*f)),
        Value::F64(f) => write_f64(out, *f),
        Value::String(s) => {
            let b = s.as_bytes();
            write_len(out, b.len(), Some((32, 0xA0)), [0xD9, 0xDA, 0xDB]);
            out.extend_from_slice(b);
        }
        Value::Binary(b) => {
            write_len(out, b.len(), None, [0xC4, 0xC5, 0xC6]);
            out.extend_from_slice(b);
        }
        Value::Array(a) => {
            write_len(out, a.len(), Some((16, 0x90)), [0, 0xDC, 0xDD]);
            for x in a {
                write(out, x);
            }
        }
        Value::Map(m) => {
            // msgpackr (useRecords: false) writes every object as a map16, however small.
            if m.len() < 0x1_0000 {
                out.push(0xDE);
                out.extend_from_slice(&(m.len() as u16).to_be_bytes());
            } else {
                out.push(0xDF);
                out.extend_from_slice(&(m.len() as u32).to_be_bytes());
            }
            for (k, x) in m {
                write(out, k);
                write(out, x);
            }
        }
        Value::Ext(t, d) => {
            match d.len() {
                1 => out.push(0xD4),
                2 => out.push(0xD5),
                4 => out.push(0xD6),
                8 => out.push(0xD7),
                16 => out.push(0xD8),
                n => write_len(out, n, None, [0xC7, 0xC8, 0xC9]),
            }
            out.push(*t as u8);
            out.extend_from_slice(d);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Value helpers: any numeric encoding is accepted for any numeric field (WIRE-50).
// ---------------------------------------------------------------------------------------------

/// A number in any msgpack encoding as an `f64` (`u64`/`i64` beyond 2^53 lose precision, as
/// JavaScript's own decoding of them does).
pub(crate) fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => i.as_f64(),
        Value::F32(f) => Some(f64::from(*f)),
        Value::F64(f) => Some(*f),
        _ => None,
    }
}

/// The msgpackr `undefined` marker: `fixext1` of type 0 holding `0x00` (`D4 00 00`).
pub(crate) fn is_undefined(v: &Value) -> bool {
    matches!(v, Value::Ext(0, d) if d.as_slice() == [0u8])
}

/// A map member by string key (the last one wins, as in a JS object). `undefined` is absent.
pub(crate) fn get<'a>(m: &'a Value, key: &str) -> Option<&'a Value> {
    let Value::Map(entries) = m else {
        return None;
    };
    entries
        .iter()
        .rev()
        .find(|(k, _)| k.as_str() == Some(key))
        .map(|(_, v)| v)
        .filter(|v| !is_undefined(v))
}

/// A JSON number: integral doubles within +-2^53 become integers, so consumers deserialising to
/// `u64`/`i64` accept an epoch-millisecond timestamp that arrived as a float64.
fn json_number(f: f64) -> serde_json::Value {
    if f.fract() == 0.0 && f.abs() <= 9_007_199_254_740_992.0 {
        return serde_json::Value::from(f as i64);
    }
    serde_json::Number::from_f64(f).map_or(serde_json::Value::Null, serde_json::Value::Number)
}

/// msgpack to JSON for the payloads kept as [`serde_json::Value`]: an `undefined` member is an
/// absent key, `bin` is an array of numbers, a non-finite number is `null`, a non-string map key
/// is its decimal or textual form, and any other extension is `null`.
pub fn to_json(v: &Value) -> serde_json::Value {
    use serde_json::Value as J;
    match v {
        Value::Nil => J::Null,
        Value::Boolean(b) => J::Bool(*b),
        Value::Integer(i) => {
            if let Some(n) = i.as_i64() {
                J::from(n)
            } else if let Some(n) = i.as_u64() {
                J::from(n)
            } else {
                J::Null
            }
        }
        Value::F32(f) => json_number(f64::from(*f)),
        Value::F64(f) => json_number(*f),
        Value::String(s) => J::String(s.as_str().map_or_else(
            || String::from_utf8_lossy(s.as_bytes()).into_owned(),
            str::to_owned,
        )),
        Value::Binary(b) => J::Array(b.iter().map(|x| J::from(*x)).collect()),
        Value::Array(a) => J::Array(a.iter().map(to_json).collect()),
        Value::Map(m) => {
            let mut o = serde_json::Map::new();
            for (k, x) in m {
                if is_undefined(x) {
                    continue;
                }
                // A JS object key is a string; the scalars a peer might use as one read as their
                // text, and a key that is a container has no sensible text, so its member is
                // dropped (stringifying it would also let a nesting of keys double its escaping
                // at every level: 3 KB of input once became 1.9 GB of JSON).
                let key = match k {
                    Value::String(s) => s.as_str().map_or_else(
                        || String::from_utf8_lossy(s.as_bytes()).into_owned(),
                        str::to_owned,
                    ),
                    Value::Integer(i) => i.to_string(),
                    Value::Boolean(b) => b.to_string(),
                    Value::Nil => "null".to_owned(),
                    Value::F32(_) | Value::F64(_) => match to_json(k) {
                        J::Number(n) => n.to_string(),
                        _ => continue,
                    },
                    Value::Binary(_) | Value::Array(_) | Value::Map(_) | Value::Ext(..) => continue,
                };
                o.insert(key, to_json(x));
            }
            J::Object(o)
        }
        Value::Ext(..) => J::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_what_msgpackr_writes() {
        let m = Value::Map(vec![
            (Value::from("col"), Value::from(3)),
            (Value::from("row"), Value::from(4)),
        ]);
        assert_eq!(
            pack(&m),
            [
                0xDE, 0, 2, 0xA3, b'c', b'o', b'l', 3, 0xA3, b'r', b'o', b'w', 4
            ]
        );
        assert_eq!(pack(&Value::F64(5.0)), [5]);
        assert_eq!(pack(&Value::F64(-0.0)), [0]);
        assert_eq!(pack(&Value::F64(0.5))[0], 0xCB);
        assert_eq!(pack(&Value::F64(4_294_967_296.0))[0], 0xCB);
        assert_eq!(pack(&Value::from(-33)), [0xD0, 0xDF]);
        assert_eq!(pack(&Value::from(-40000)), [0xD2, 0xFF, 0xFF, 0x63, 0xC0]);
        assert_eq!(
            pack(&Value::from(4_294_967_295u64)),
            [0xCE, 255, 255, 255, 255]
        );
        assert_eq!(
            pack(&Value::Array((0..16).map(Value::from).collect()))[..3],
            [0xDC, 0, 16]
        );
    }

    #[test]
    fn reads_what_it_writes_and_refuses_lies() {
        let v = Value::Map(vec![(
            Value::from("a"),
            Value::Array(vec![Value::from(1), Value::Nil]),
        )]);
        assert_eq!(unpack(&pack(&v)).unwrap(), v);
        // An array that claims 4 billion elements in a 5-byte input.
        assert_eq!(
            unpack(&[0xDD, 0xFF, 0xFF, 0xFF, 0xFF]),
            Err(MsgpackError::Truncated)
        );
        assert_eq!(unpack(&[0xC0, 0xC0]), Err(MsgpackError::Trailing));
        let deep: Vec<u8> = std::iter::repeat_n(0x91u8, 200).chain([0xC0]).collect();
        assert_eq!(unpack(&deep), Err(MsgpackError::TooDeep));
    }

    #[test]
    fn json_keys_are_text_and_container_keys_are_dropped() {
        let small = Value::Map(vec![
            (Value::Array(vec![Value::from(1)]), Value::from(2)),
            (Value::from(7), Value::from(3)),
            (Value::F64(1.5), Value::from(4)),
        ]);
        let j = to_json(&small);
        assert_eq!(
            j.as_object().unwrap().len(),
            2,
            "the array-keyed member is dropped: {j}"
        );
        assert_eq!(j["7"], 3);
        assert_eq!(j["1.5"], 4);
    }

    #[test]
    fn json_keeps_epoch_ms_as_an_integer_and_drops_undefined() {
        let v = unpack(&[
            0xDE, 0, 3, 0xA1, b'a', 0xCB, 0x42, 0x79, 0x36, 0xCF, 0x7C, 0xF0, 0, 0, 0xA1, b'b',
            0xD4, 0, 0, 0xA1, b'c', 0xC0,
        ])
        .unwrap();
        let j = to_json(&v);
        assert_eq!(j["a"].as_i64(), Some(1_732_700_000_000));
        assert!(j.get("b").is_none());
        assert!(j["c"].is_null());
    }
}
