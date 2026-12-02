//! Primitive encodings of `@colyseus/schema` (wire.md §3.6): little-endian integers, the
//! varint-like `number` and the length-prefixed `string`, read with explicit bounds checks.
//!
//! Where the JS decoder tolerates an odd byte (`number()` of an unknown prefix is `undefined`, a
//! `string` with an unknown prefix reads as empty) this reader does the same, so the two stay in
//! step on a stream the server could never produce. Running off the end of the input is the one
//! thing it refuses: JS reads `undefined` there, here it is an [`Eof`] and the caller drops the
//! frame.

/// The input ended inside a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Eof;

/// A cursor over a byte slice.
#[derive(Debug, Clone)]
pub(crate) struct Reader<'a> {
    /// The whole input.
    pub b: &'a [u8],
    /// Next byte to read.
    pub pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(b: &'a [u8]) -> Reader<'a> {
        Reader { b, pos: 0 }
    }

    pub(crate) fn at(b: &'a [u8], pos: usize) -> Reader<'a> {
        Reader { b, pos }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.b.len().saturating_sub(self.pos)
    }

    pub(crate) fn peek(&self) -> Option<u8> {
        self.b.get(self.pos).copied()
    }

    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], Eof> {
        if self.remaining() < n {
            return Err(Eof);
        }
        let s = &self.b[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    pub(crate) fn rest(&mut self) -> &'a [u8] {
        let s = &self.b[self.pos.min(self.b.len())..];
        self.pos = self.b.len();
        s
    }

    fn arr<const N: usize>(&mut self) -> Result<[u8; N], Eof> {
        let s = self.take(N)?;
        let mut a = [0u8; N];
        a.copy_from_slice(s);
        Ok(a)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, Eof> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn i8(&mut self) -> Result<i8, Eof> {
        Ok(self.u8()? as i8)
    }

    pub(crate) fn u16(&mut self) -> Result<u16, Eof> {
        Ok(u16::from_le_bytes(self.arr()?))
    }

    pub(crate) fn i16(&mut self) -> Result<i16, Eof> {
        Ok(i16::from_le_bytes(self.arr()?))
    }

    pub(crate) fn u32(&mut self) -> Result<u32, Eof> {
        Ok(u32::from_le_bytes(self.arr()?))
    }

    pub(crate) fn i32(&mut self) -> Result<i32, Eof> {
        Ok(i32::from_le_bytes(self.arr()?))
    }

    pub(crate) fn f32(&mut self) -> Result<f32, Eof> {
        Ok(f32::from_le_bytes(self.arr()?))
    }

    pub(crate) fn f64(&mut self) -> Result<f64, Eof> {
        Ok(f64::from_le_bytes(self.arr()?))
    }

    /// `int64` as the JS decoder computes it: `high * 2^32 + low` in a double.
    pub(crate) fn i64_js(&mut self) -> Result<f64, Eof> {
        let low = f64::from(self.u32()?);
        let high = f64::from(self.i32()?) * 4_294_967_296.0;
        Ok(high + low)
    }

    /// `uint64` as the JS decoder computes it.
    pub(crate) fn u64_js(&mut self) -> Result<f64, Eof> {
        let low = f64::from(self.u32()?);
        let high = f64::from(self.u32()?) * 4_294_967_296.0;
        Ok(high + low)
    }

    pub(crate) fn bool(&mut self) -> Result<bool, Eof> {
        Ok(self.u8()? > 0)
    }

    /// `decode.string`: prefix below 0xC0 is a fixstr (length `prefix & 0x1F`, a JS quirk that
    /// also applies to prefixes 0x00..0x9F), 0xD9/0xDA/0xDB carry a u8/u16/u32 length, anything
    /// else reads as the empty string without consuming a length.
    pub(crate) fn string(&mut self) -> Result<String, Eof> {
        let prefix = self.u8()?;
        let len = if prefix < 0xC0 {
            usize::from(prefix & 0x1F)
        } else if prefix == 0xD9 {
            usize::from(self.u8()?)
        } else if prefix == 0xDA {
            usize::from(self.u16()?)
        } else if prefix == 0xDB {
            self.u32()? as usize
        } else {
            return Ok(String::new());
        };
        let bytes = self.take(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    /// `decode.number`: `Ok(None)` is JS `undefined` (an unknown prefix byte, which is consumed).
    pub(crate) fn number(&mut self) -> Result<Option<f64>, Eof> {
        let prefix = self.u8()?;
        Ok(Some(match prefix {
            0x00..=0x7F => f64::from(prefix),
            0xCA => f64::from(self.f32()?),
            0xCB => self.f64()?,
            0xCC => f64::from(self.u8()?),
            0xCD => f64::from(self.u16()?),
            0xCE => f64::from(self.u32()?),
            0xCF => self.u64_js()?,
            0xD0 => f64::from(self.i8()?),
            0xD1 => f64::from(self.i16()?),
            0xD2 => f64::from(self.i32()?),
            0xD3 => self.i64_js()?,
            0xE0..=0xFF => -(f64::from(0xFFu32 - u32::from(prefix) + 1)),
            _ => return Ok(None),
        }))
    }

    /// A `number` that must be present and a non-negative integer that fits a `u32` (refIds,
    /// collection indices). Anything else is `Ok(None)`.
    pub(crate) fn index(&mut self) -> Result<Option<u32>, Eof> {
        Ok(self.number()?.and_then(f64_to_u32))
    }
}

/// `f` as a `u32` when it is a non-negative whole number in range.
pub(crate) fn f64_to_u32(f: f64) -> Option<u32> {
    (f >= 0.0 && f <= f64::from(u32::MAX) && f.fract() == 0.0).then_some(f as u32)
}

/// ROOM_DATA type detection (`stringCheck`): `0xA1..=0xBF`, `0xD9`, `0xDA`, `0xDB`. An empty
/// string (`0xA0`) is not a string here, so a message type is never empty.
pub(crate) fn is_string_prefix(b: u8) -> bool {
    (b > 0xA0 && b < 0xC0) || b == 0xD9 || b == 0xDA || b == 0xDB
}

/// Schema-encodes a string (`encode.string`): the form of a ROOM_DATA type.
pub(crate) fn encode_string(out: &mut Vec<u8>, s: &str) {
    let b = s.as_bytes();
    let n = b.len();
    if n < 32 {
        out.push(0xA0 | n as u8);
    } else if n < 0x100 {
        out.extend_from_slice(&[0xD9, n as u8]);
    } else if n < 0x1_0000 {
        out.push(0xDA);
        out.extend_from_slice(&(n as u16).to_le_bytes());
    } else {
        out.push(0xDB);
        out.extend_from_slice(&(n as u32).to_le_bytes());
    }
    out.extend_from_slice(b);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(bytes: &[u8]) -> Option<f64> {
        Reader::new(bytes).number().unwrap()
    }

    #[test]
    fn numbers_at_every_prefix() {
        assert_eq!(num(&[0x7F]), Some(127.0));
        assert_eq!(num(&[0xCC, 0x80]), Some(128.0));
        assert_eq!(num(&[0xCD, 0x00, 0x01]), Some(256.0));
        assert_eq!(num(&[0xCE, 0xFF, 0xFF, 0xFF, 0xFF]), Some(4_294_967_295.0));
        assert_eq!(num(&[0xFF]), Some(-1.0));
        assert_eq!(num(&[0xE0]), Some(-32.0));
        assert_eq!(num(&[0xD0, 0xDF]), Some(-33.0));
        assert_eq!(num(&[0xD1, 0x00, 0x80]), Some(-32768.0));
        assert_eq!(num(&[0xD2, 0x00, 0x00, 0x00, 0x80]), Some(-2_147_483_648.0));
        assert_eq!(num(&[0x90]), None, "an unknown prefix is JS undefined");
        assert_eq!(Reader::new(&[0xCD, 0x01]).number(), Err(Eof));
    }

    #[test]
    fn strings_follow_the_js_prefix_rules() {
        assert_eq!(Reader::new(&[0xA0]).string().unwrap(), "");
        assert_eq!(Reader::new(&[0xA2, b'h', b'i']).string().unwrap(), "hi");
        let mut v = vec![0xD9, 40];
        v.extend(std::iter::repeat_n(b'x', 40));
        assert_eq!(Reader::new(&v).string().unwrap().len(), 40);
        assert_eq!(Reader::new(&[0xA5, b'a']).string(), Err(Eof));
    }

    #[test]
    fn type_strings_round_trip_and_the_empty_one_is_not_a_string() {
        let mut o = Vec::new();
        encode_string(&mut o, "chat");
        assert!(is_string_prefix(o[0]));
        assert_eq!(Reader::new(&o).string().unwrap(), "chat");
        assert!(!is_string_prefix(0xA0));
    }
}
