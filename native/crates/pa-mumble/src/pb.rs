//! A minimal protobuf wire codec: just enough for the dozen Mumble control messages this client
//! speaks (`protobuf.ts`). Field meanings live in [`crate::protocol`]; this file only knows tags,
//! wire types and lengths.
//!
//! The varint here is the standard LEB128. Mumble's voice packets use a different one
//! ([`crate::varint`]).
//!
//! It is hand-written rather than generated because the reader's tolerance IS the contract: a
//! peer's garbage yields whatever parsed before it (never an error), an absent field is not a
//! default one, and a repeated field is only understood unpacked. A strict generated decoder would
//! change the behaviour on exactly the frames nobody tests by hand.

use std::collections::BTreeMap;

const WIRE_VARINT: u64 = 0;
const WIRE_64: u64 = 1;
const WIRE_LEN: u64 = 2;
const WIRE_32: u64 = 5;

/// Builds one message. Fields are written in the order they are called, and only when called.
#[derive(Debug, Default, Clone)]
pub struct Writer {
    out: Vec<u8>,
}

impl Writer {
    /// An empty message.
    pub fn new() -> Self {
        Self::default()
    }

    fn leb(&mut self, mut v: u64) {
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            if v > 0 {
                self.out.push(byte | 0x80);
            } else {
                self.out.push(byte);
                break;
            }
        }
    }

    fn tag(&mut self, field: u32, wire: u64) {
        self.leb((u64::from(field) << 3) | wire);
    }

    /// A varint field. A negative number is written as 64-bit two's complement, as protobuf does.
    pub fn varint(mut self, field: u32, value: i64) -> Self {
        self.tag(field, WIRE_VARINT);
        self.leb(value as u64);
        self
    }

    /// An unsigned varint field.
    pub fn uvarint(mut self, field: u32, value: u64) -> Self {
        self.tag(field, WIRE_VARINT);
        self.leb(value);
        self
    }

    /// A bool field.
    pub fn bool(self, field: u32, value: bool) -> Self {
        self.uvarint(field, u64::from(value))
    }

    /// A length-delimited field.
    pub fn bytes(mut self, field: u32, value: &[u8]) -> Self {
        self.tag(field, WIRE_LEN);
        self.leb(value.len() as u64);
        self.out.extend_from_slice(value);
        self
    }

    /// A string field (UTF-8).
    pub fn string(self, field: u32, value: &str) -> Self {
        self.bytes(field, value.as_bytes())
    }

    /// The encoded message.
    pub fn finish(self) -> Vec<u8> {
        self.out
    }
}

/// One occurrence of a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value<'a> {
    /// A varint (`wire type 0`). Values above 2^53 convert to a number with loss, as in the
    /// original; a `u128` holds up to the 77 bits its reader accepts.
    Varint(u128),
    /// Length-delimited, or a fixed 32/64-bit value kept as raw bytes.
    Bytes(&'a [u8]),
}

/// A parsed message: field number to its occurrences, in order.
#[derive(Debug, Default, Clone)]
pub struct Fields<'a> {
    map: BTreeMap<u64, Vec<Value<'a>>>,
}

fn read_leb(buf: &[u8], off: usize) -> Option<(u128, usize)> {
    let mut value: u128 = 0;
    let mut shift: u32 = 0;
    let mut i = off;
    loop {
        let byte = *buf.get(i)?;
        i += 1;
        value |= u128::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift > 70 {
            return None; // overlong
        }
    }
    Some((value, i))
}

/// Parses a message. Malformed input yields whatever was read so far rather than failing: a peer
/// sending garbage must not take the connection down. Stops at field number 0, a group wire type,
/// a length past the end, or a truncated or overlong varint.
pub fn read(buf: &[u8]) -> Fields<'_> {
    let mut out = Fields::default();
    let mut off = 0usize;
    while off < buf.len() {
        let Some((tag, next)) = read_leb(buf, off) else {
            break;
        };
        off = next;
        let field = (tag >> 3) as u64;
        let wire = (tag & 7) as u64;
        if field == 0 {
            break;
        }
        match wire {
            WIRE_VARINT => {
                let Some((v, next)) = read_leb(buf, off) else {
                    break;
                };
                off = next;
                out.map.entry(field).or_default().push(Value::Varint(v));
            }
            WIRE_LEN => {
                let Some((len, next)) = read_leb(buf, off) else {
                    break;
                };
                off = next;
                let Ok(n) = usize::try_from(len) else {
                    break;
                };
                if off.checked_add(n).is_none_or(|end| end > buf.len()) {
                    break;
                }
                out.map
                    .entry(field)
                    .or_default()
                    .push(Value::Bytes(&buf[off..off + n]));
                off += n;
            }
            WIRE_64 => {
                if off + 8 > buf.len() {
                    break;
                }
                out.map
                    .entry(field)
                    .or_default()
                    .push(Value::Bytes(&buf[off..off + 8]));
                off += 8;
            }
            WIRE_32 => {
                if off + 4 > buf.len() {
                    break;
                }
                out.map
                    .entry(field)
                    .or_default()
                    .push(Value::Bytes(&buf[off..off + 4]));
                off += 4;
            }
            _ => break, // deprecated group wire types: nothing sane to skip to
        }
    }
    out
}

/// A varint as the original's `Number(...)` sees it: exact up to 2^53, a float beyond.
fn as_number(v: u128) -> f64 {
    v as f64
}

impl<'a> Fields<'a> {
    fn first(&self, field: u64) -> Option<&Value<'a>> {
        self.map.get(&field).and_then(|v| v.first())
    }

    /// Whether the field occurred at all.
    pub fn has(&self, field: u64) -> bool {
        self.map.contains_key(&field)
    }

    /// `pbNum`: the first occurrence as a number; a missing or non-varint field reads as `def`.
    pub fn num(&self, field: u64, def: f64) -> f64 {
        match self.first(field) {
            Some(Value::Varint(v)) => as_number(*v),
            _ => def,
        }
    }

    /// `pbNumOpt`: `None` only when the field is absent (a present non-varint reads as 0).
    pub fn num_opt(&self, field: u64) -> Option<f64> {
        self.has(field).then(|| self.num(field, 0.0))
    }

    /// The first occurrence as an unsigned 32-bit number (the low 32 bits of the value).
    pub fn u32(&self, field: u64) -> u32 {
        self.num(field, 0.0) as u64 as u32
    }

    /// As [`Self::u32`], `None` when absent.
    pub fn u32_opt(&self, field: u64) -> Option<u32> {
        self.num_opt(field).map(|n| n as u64 as u32)
    }

    /// A 32-bit signed field (`int32`): a negative value arrives as a 64-bit two's complement
    /// varint, which the original read as a huge positive float; it is read as it was written.
    pub fn i32_opt(&self, field: u64) -> Option<i32> {
        match self.first(field) {
            Some(Value::Varint(v)) => Some(*v as u64 as i64 as i32),
            Some(Value::Bytes(_)) => Some(0),
            None => None,
        }
    }

    /// `pbBool`.
    pub fn bool(&self, field: u64, def: bool) -> bool {
        match self.first(field) {
            Some(Value::Varint(v)) => *v != 0,
            _ => def,
        }
    }

    /// `pbBoolOpt`.
    pub fn bool_opt(&self, field: u64) -> Option<bool> {
        self.has(field).then(|| self.bool(field, false))
    }

    /// `pbStr`: UTF-8 decoded as `TextDecoder` does (invalid sequences become U+FFFD and a leading
    /// byte order mark is dropped); a missing or non-bytes field reads as `def`.
    pub fn str(&self, field: u64, def: &str) -> String {
        match self.first(field) {
            Some(Value::Bytes(b)) => decode_utf8(b),
            _ => def.to_owned(),
        }
    }

    /// `pbStrOpt`: `None` only when absent.
    pub fn str_opt(&self, field: u64) -> Option<String> {
        self.has(field).then(|| self.str(field, ""))
    }

    /// `pbNums`: every varint occurrence of a repeated field. Length-delimited (packed)
    /// occurrences are dropped, exactly as the original's unpacked-only reader does.
    pub fn u32s(&self, field: u64) -> Vec<u32> {
        self.map
            .get(&field)
            .map(|vs| {
                vs.iter()
                    .filter_map(|v| match v {
                        Value::Varint(n) => Some(*n as u64 as u32),
                        Value::Bytes(_) => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// `new TextDecoder().decode(bytes)`: lossy UTF-8 with the BOM consumed.
pub fn decode_utf8(b: &[u8]) -> String {
    let b = b.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(b);
    String::from_utf8_lossy(b).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_matches_the_original_encoding() {
        let m = Writer::new()
            .varint(1, 0x0001_0400)
            .string(2, "pixel-agents")
            .finish();
        assert_eq!(&m[..4], &[0x08, 0x80, 0x88, 0x04]);
        // A negative number is a ten-byte two's complement varint.
        assert_eq!(
            Writer::new().varint(1, -1).finish(),
            [
                0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01
            ]
        );
    }

    #[test]
    fn reader_stops_at_garbage_and_keeps_what_it_has() {
        let f = read(&[0x08, 0x2a, 0xff, 0xff, 0xff]);
        assert_eq!(f.u32(1), 42);
        let f = read(&[0x0a, 0x7f]);
        assert!(!f.has(1));
        let f = read(&[0x00, 0x08, 0x01]);
        assert!(!f.has(1), "field 0 stops the read");
        assert!(!read(&[0x0b]).has(1), "group wire type stops");
    }

    #[test]
    fn present_is_not_default() {
        let f = read(&[0x08, 0x00]);
        assert_eq!(f.num_opt(1), Some(0.0));
        assert_eq!(f.num_opt(2), None);
        assert_eq!(f.bool_opt(1), Some(false));
        assert!(f.str_opt(1).as_deref() == Some(""));
    }

    #[test]
    fn packed_repeated_is_dropped() {
        // field 21 as a packed run: length-delimited, not a varint.
        let f = read(&[0xaa, 0x01, 0x02, 0x03, 0x04]);
        assert!(f.u32s(21).is_empty());
        let f = read(&[0xa8, 0x01, 0x03, 0xa8, 0x01, 0x04]);
        assert_eq!(f.u32s(21), vec![3, 4]);
    }

    #[test]
    fn text_decoder_strips_the_bom() {
        assert_eq!(decode_utf8(&[0xef, 0xbb, 0xbf, 0x41]), "A");
        assert_eq!(decode_utf8(&[0x41, 0xff]), "A\u{fffd}");
    }
}
