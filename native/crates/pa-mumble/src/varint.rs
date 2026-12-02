//! Mumble's own variable-length integer, used inside voice packets (`varint.ts`).
//!
//! This is NOT protobuf's LEB128: it is big-endian and prefix-tagged (the upstream client's
//! `PacketDataStream`). Protobuf varints live in [`crate::pb`]; the two must never be mixed.

/// Why a varint could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("readVarint: truncated input")]
pub struct Truncated;

/// Encodes a non-negative integer in its shortest form (the negative forms exist upstream but a
/// client never produces them). Values at or above 2^28 use the five-byte `0xF0` form and keep
/// only their low 32 bits, as the original's `>>> 0` does.
pub fn encode(value: u64) -> Vec<u8> {
    let v = value;
    if v < 0x80 {
        vec![v as u8]
    } else if v < 0x4000 {
        vec![0x80 | (v >> 8) as u8, (v & 0xff) as u8]
    } else if v < 0x20_0000 {
        vec![0xc0 | (v >> 16) as u8, (v >> 8) as u8, v as u8]
    } else if v < 0x1000_0000 {
        vec![
            0xe0 | (v >> 24) as u8,
            (v >> 16) as u8,
            (v >> 8) as u8,
            v as u8,
        ]
    } else {
        let u = v as u32;
        let b = u.to_be_bytes();
        vec![0xf0, b[0], b[1], b[2], b[3]]
    }
}

/// Appends the encoding of `value` to `out`.
pub fn encode_into(value: u64, out: &mut Vec<u8>) {
    out.extend_from_slice(&encode(value));
}

fn need(buf: &[u8], off: usize, n: usize) -> Result<(), Truncated> {
    if off + n > buf.len() {
        Err(Truncated)
    } else {
        Ok(())
    }
}

/// Decodes one varint at `off`: its value (negative forms are the bitwise NOT, hence `i64`) and
/// the offset just past it. The 64-bit form is read as a float would hold it in JavaScript
/// (exact up to 2^53), which is what a `uint64` sequence number can ever be here.
pub fn read(buf: &[u8], off: usize) -> Result<(i64, usize), Truncated> {
    need(buf, off, 1)?;
    let v = buf[off];
    // The prefix tests must stay in this order: the 0xF0 family overlaps the 0xE0 and 0xC0 masks.
    if v & 0x80 == 0x00 {
        return Ok((i64::from(v & 0x7f), off + 1));
    }
    if v & 0xc0 == 0x80 {
        need(buf, off, 2)?;
        return Ok((
            (i64::from(v & 0x3f) << 8) | i64::from(buf[off + 1]),
            off + 2,
        ));
    }
    if v & 0xf0 == 0xf0 {
        return match v & 0xfc {
            0xf0 => {
                need(buf, off, 5)?;
                let value =
                    u32::from_be_bytes([buf[off + 1], buf[off + 2], buf[off + 3], buf[off + 4]]);
                Ok((i64::from(value), off + 5))
            }
            0xf4 => {
                need(buf, off, 9)?;
                let mut value = 0f64;
                for i in 1..=8 {
                    value = value * 256.0 + f64::from(buf[off + i]);
                }
                Ok((value as i64, off + 9))
            }
            0xf8 => {
                let (inner, next) = read(buf, off + 1)?;
                // JavaScript's `~` works on int32: the inner value is truncated to 32 bits first.
                Ok((i64::from(!(inner as i32)), next))
            }
            _ => Ok((i64::from(!i32::from(v & 0x03)), off + 1)),
        };
    }
    if v & 0xf0 == 0xe0 {
        need(buf, off, 4)?;
        let value = (i64::from(v & 0x0f) << 24)
            | (i64::from(buf[off + 1]) << 16)
            | (i64::from(buf[off + 2]) << 8)
            | i64::from(buf[off + 3]);
        return Ok((value, off + 4));
    }
    need(buf, off, 3)?;
    Ok((
        (i64::from(v & 0x1f) << 16) | (i64::from(buf[off + 1]) << 8) | i64::from(buf[off + 2]),
        off + 3,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mumble_30_golden_encodings() {
        let cases: [(u64, &[u8]); 10] = [
            (0, &[0x00]),
            (127, &[0x7f]),
            (128, &[0x80, 0x80]),
            (16383, &[0xbf, 0xff]),
            (16384, &[0xc0, 0x40, 0x00]),
            (2_097_151, &[0xdf, 0xff, 0xff]),
            (2_097_152, &[0xe0, 0x20, 0x00, 0x00]),
            (268_435_455, &[0xef, 0xff, 0xff, 0xff]),
            (268_435_456, &[0xf0, 0x10, 0x00, 0x00, 0x00]),
            (4_294_967_295, &[0xf0, 0xff, 0xff, 0xff, 0xff]),
        ];
        for (v, bytes) in cases {
            assert_eq!(encode(v), bytes, "encode {v}");
            assert_eq!(read(bytes, 0), Ok((v as i64, bytes.len())), "read {v}");
        }
    }

    #[test]
    fn truncation_is_an_error() {
        assert_eq!(read(&[], 0), Err(Truncated));
        assert_eq!(read(&[0x80], 0), Err(Truncated));
        assert_eq!(read(&[0xf0, 1, 2], 0), Err(Truncated));
        assert_eq!(read(&[0xf4, 1, 2, 3], 0), Err(Truncated));
        assert_eq!(read(&[0xf8], 0), Err(Truncated));
    }
}
