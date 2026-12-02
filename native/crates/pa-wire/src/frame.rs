//! The frame layer (wire.md §3.5, §3.7): byte 0 is the protocol code in bits 0-4 and the
//! modifiers in bits 5-7, followed by a body whose grammar the code decides.

use crate::msgpack::{self, MsgpackError};
use crate::prim::{Reader, is_string_prefix};
use rmpv::Value as MsgValue;

/// Protocol codes (byte 0, bits 0-4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Code {
    /// 10
    JoinRoom = 10,
    /// 11
    Error = 11,
    /// 12
    LeaveRoom = 12,
    /// 13
    RoomData = 13,
    /// 14
    RoomState = 14,
    /// 15
    RoomStatePatch = 15,
    /// 16 (deprecated)
    RoomDataSchema = 16,
    /// 17
    RoomDataBytes = 17,
    /// 18
    Ping = 18,
}

impl Code {
    /// Decodes byte 0 (masked with 0x1F).
    pub fn from_byte(b: u8) -> Option<Code> {
        Some(match b & 0x1F {
            10 => Code::JoinRoom,
            11 => Code::Error,
            12 => Code::LeaveRoom,
            13 => Code::RoomData,
            14 => Code::RoomState,
            15 => Code::RoomStatePatch,
            16 => Code::RoomDataSchema,
            17 => Code::RoomDataBytes,
            18 => Code::Ping,
            _ => return None,
        })
    }
}

/// The modifier bit that prefixes a body with `[u32 LE sNow][u32 LE inputSeq]`.
const TIMED: u8 = 0x80;
/// The modifier bit that prefixes a patch body with a `u16 LE` sequence number.
const UNRELIABLE: u8 = 0x40;

/// The ROOM_DATA message type: a string or a number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MsgType {
    /// String type (`'m'`, `'arcadeLobby'`, ...).
    Str(String),
    /// Numeric type.
    Num(i64),
}

/// One parsed WebSocket frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame<'a> {
    /// Handshake.
    JoinRoom {
        /// Reconnection token.
        reconnection_token: String,
        /// Serializer id (`"schema"`).
        serializer: String,
        /// Reflection bytes for [`SchemaDecoder::from_handshake`](crate::SchemaDecoder::from_handshake)
        /// (empty when the server skipped the handshake).
        handshake: &'a [u8],
    },
    /// Join failure.
    Error {
        /// Code (e.g. 524, 526).
        code: i64,
        /// Message.
        message: String,
    },
    /// Server asks the client to leave.
    LeaveRoom,
    /// A room message.
    RoomData {
        /// Type.
        ty: MsgType,
        /// Payload (absent = `None`).
        payload: Option<MsgValue>,
    },
    /// Full state.
    RoomState(&'a [u8]),
    /// Patch.
    RoomStatePatch(&'a [u8]),
    /// Raw bytes message.
    RoomDataBytes {
        /// Type.
        ty: MsgType,
        /// Bytes.
        bytes: &'a [u8],
    },
    /// Ping echo.
    Ping,
    /// A code this client does not handle.
    Unknown(u8),
}

/// Frame-level errors.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FrameError {
    /// Empty frame.
    #[error("empty frame")]
    Empty,
    /// Truncated or malformed.
    #[error("malformed frame: {0}")]
    Malformed(String),
}

impl From<crate::prim::Eof> for FrameError {
    fn from(_: crate::prim::Eof) -> Self {
        FrameError::Malformed("truncated".to_owned())
    }
}

impl From<MsgpackError> for FrameError {
    fn from(e: MsgpackError) -> Self {
        FrameError::Malformed(e.to_string())
    }
}

/// The one-byte JOIN_ROOM acknowledgement the client sends.
pub const JOIN_ACK: [u8; 1] = [10];

/// `LEAVE_ROOM` as the client sends it.
pub const LEAVE_ROOM: [u8; 1] = [12];

/// The `PING` frame (the server echoes it).
pub const PING: [u8; 1] = [18];

fn msg_type(r: &mut Reader<'_>) -> Result<MsgType, FrameError> {
    match r.peek() {
        Some(b) if is_string_prefix(b) => Ok(MsgType::Str(r.string()?)),
        Some(_) => match r.number()? {
            Some(f) if f.fract() == 0.0 && f.abs() <= 9_007_199_254_740_992.0 => {
                Ok(MsgType::Num(f as i64))
            }
            _ => Err(FrameError::Malformed(
                "message type is neither a string nor an integer".to_owned(),
            )),
        },
        None => Err(FrameError::Malformed("truncated".to_owned())),
    }
}

impl<'a> Frame<'a> {
    /// Parses one frame (masks modifiers; a TIMED prefix is skipped).
    pub fn parse(bytes: &'a [u8]) -> Result<Frame<'a>, FrameError> {
        let (&first, _) = bytes.split_first().ok_or(FrameError::Empty)?;
        let mut r = Reader::at(bytes, 1);
        if first & TIMED != 0 {
            r.take(8)?;
        }
        let code = first & 0x1F;
        Ok(match Code::from_byte(code) {
            Some(Code::JoinRoom) => {
                let n = usize::from(r.u8()?);
                let reconnection_token = String::from_utf8_lossy(r.take(n)?).into_owned();
                let n = usize::from(r.u8()?);
                let serializer = String::from_utf8_lossy(r.take(n)?).into_owned();
                let hs = r
                    .number()?
                    .and_then(crate::prim::f64_to_u32)
                    .ok_or_else(|| {
                        FrameError::Malformed("handshake length is not a number".to_owned())
                    })?;
                let handshake = r.take(hs as usize)?;
                // Trailing tagged sections (`[tag u8][len number][bytes]`) belong to features this
                // room does not use; they are skipped by length, not interpreted.
                Frame::JoinRoom {
                    reconnection_token,
                    serializer,
                    handshake,
                }
            }
            Some(Code::Error) => {
                let code = r.number()?.ok_or_else(|| {
                    FrameError::Malformed("error code is not a number".to_owned())
                })?;
                let message = r.string()?;
                Frame::Error {
                    code: code as i64,
                    message,
                }
            }
            Some(Code::LeaveRoom) => Frame::LeaveRoom,
            Some(Code::RoomData) => {
                let ty = msg_type(&mut r)?;
                let payload = if r.remaining() > 0 {
                    Some(msgpack::unpack(r.rest())?)
                } else {
                    None
                };
                Frame::RoomData { ty, payload }
            }
            Some(Code::RoomState) => Frame::RoomState(r.rest()),
            Some(Code::RoomStatePatch) => {
                if first & UNRELIABLE != 0 {
                    // The sequence number only orders datagrams; no field of this room is
                    // @unreliable, so there is nothing to reorder.
                    r.take(2)?;
                }
                Frame::RoomStatePatch(r.rest())
            }
            Some(Code::RoomDataBytes) => {
                let ty = msg_type(&mut r)?;
                Frame::RoomDataBytes {
                    ty,
                    bytes: r.rest(),
                }
            }
            Some(Code::Ping) => Frame::Ping,
            Some(Code::RoomDataSchema) | None => Frame::Unknown(code),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_codes_mask_modifiers() {
        assert_eq!(Code::from_byte(0x80 | 15), Some(Code::RoomStatePatch));
        assert_eq!(Code::from_byte(10), Some(Code::JoinRoom));
        assert_eq!(Code::from_byte(31), None);
    }

    #[test]
    fn join_room_with_and_without_a_handshake() {
        let mut f = vec![10, 3, b'a', b'b', b'c', 6];
        f.extend_from_slice(b"schema");
        f.extend_from_slice(&[3, 1, 2, 3]);
        match Frame::parse(&f).unwrap() {
            Frame::JoinRoom {
                reconnection_token,
                serializer,
                handshake,
            } => {
                assert_eq!(reconnection_token, "abc");
                assert_eq!(serializer, "schema");
                assert_eq!(handshake, [1, 2, 3]);
            }
            other => panic!("{other:?}"),
        }
        let mut g = vec![10, 1, b'x', 6];
        g.extend_from_slice(b"schema");
        g.push(0);
        assert!(
            matches!(Frame::parse(&g).unwrap(), Frame::JoinRoom { handshake, .. } if handshake.is_empty())
        );
        // A handshake that claims more bytes than the frame holds.
        assert!(Frame::parse(&[10, 0, 0, 5, 1]).is_err());
    }

    #[test]
    fn error_leave_ping_and_unknown() {
        // ERROR 526 "unauthorized"
        let mut e = vec![11, 0xCD, 0x0E, 0x02, 0xAC];
        e.extend_from_slice(b"unauthorized");
        assert_eq!(
            Frame::parse(&e).unwrap(),
            Frame::Error {
                code: 526,
                message: "unauthorized".into()
            }
        );
        assert_eq!(Frame::parse(&[12]).unwrap(), Frame::LeaveRoom);
        assert_eq!(Frame::parse(&[18]).unwrap(), Frame::Ping);
        assert_eq!(Frame::parse(&[21, 1]).unwrap(), Frame::Unknown(21));
        assert_eq!(Frame::parse(&[]), Err(FrameError::Empty));
    }

    #[test]
    fn timed_prefix_is_skipped_and_unreliable_patch_loses_its_sequence() {
        let mut f = vec![0x80 | 14];
        f.extend_from_slice(&[0; 8]);
        f.extend_from_slice(&[9, 9]);
        assert_eq!(Frame::parse(&f).unwrap(), Frame::RoomState(&[9, 9]));
        assert_eq!(
            Frame::parse(&[0x40 | 15, 1, 0, 7]).unwrap(),
            Frame::RoomStatePatch(&[7])
        );
        assert!(Frame::parse(&[0x80 | 14, 1, 2]).is_err());
    }

    #[test]
    fn room_data_types_and_payload_presence() {
        // type "m", payload {} (map16 with no members)
        let f = [13, 0xA1, b'm', 0xDE, 0, 0];
        assert_eq!(
            Frame::parse(&f).unwrap(),
            Frame::RoomData {
                ty: MsgType::Str("m".into()),
                payload: Some(MsgValue::Map(vec![]))
            }
        );
        // no payload bytes at all
        assert_eq!(
            Frame::parse(&[13, 0xA1, b'm']).unwrap(),
            Frame::RoomData {
                ty: MsgType::Str("m".into()),
                payload: None
            }
        );
        // numeric type 7
        assert!(matches!(
            Frame::parse(&[13, 7, 0xC0]).unwrap(),
            Frame::RoomData {
                ty: MsgType::Num(7),
                ..
            }
        ));
        // trailing bytes after the payload: msgpackr's unpack throws on these, so the frame is lost
        assert!(Frame::parse(&[13, 0xA1, b'm', 0xC0, 0xC0]).is_err());
        assert_eq!(
            Frame::parse(&[17, 0xA1, b'x', 1, 2]).unwrap(),
            Frame::RoomDataBytes {
                ty: MsgType::Str("x".into()),
                bytes: &[1, 2]
            }
        );
    }
}
