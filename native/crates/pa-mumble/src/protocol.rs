//! Mumble's message layer (`protocol.ts`): TCP framing, the control messages this client needs, and
//! the legacy UDP voice packet it only ever carries tunnelled over TCP.
//!
//! Framing: `[u16 BE type][u32 BE length][payload]`.

use crate::pb::{self, Writer};
use crate::varint;

/// Message type ids (`MSG`).
pub mod msg {
    /// `Version`.
    pub const VERSION: u16 = 0;
    /// `UDPTunnel`: a voice packet inside the control stream.
    pub const UDP_TUNNEL: u16 = 1;
    /// `Authenticate`.
    pub const AUTHENTICATE: u16 = 2;
    /// `Ping`.
    pub const PING: u16 = 3;
    /// `Reject`.
    pub const REJECT: u16 = 4;
    /// `ServerSync`.
    pub const SERVER_SYNC: u16 = 5;
    /// `ChannelRemove`.
    pub const CHANNEL_REMOVE: u16 = 6;
    /// `ChannelState`.
    pub const CHANNEL_STATE: u16 = 7;
    /// `UserRemove`.
    pub const USER_REMOVE: u16 = 8;
    /// `UserState`.
    pub const USER_STATE: u16 = 9;
    /// `TextMessage`.
    pub const TEXT_MESSAGE: u16 = 11;
    /// `PermissionDenied`.
    pub const PERMISSION_DENIED: u16 = 12;
    /// `CryptSetup` (ignored: there is no UDP).
    pub const CRYPT_SETUP: u16 = 15;
    /// `PermissionQuery`.
    pub const PERMISSION_QUERY: u16 = 20;
    /// `CodecVersion`.
    pub const CODEC_VERSION: u16 = 21;
    /// `ServerConfig` (ignored).
    pub const SERVER_CONFIG: u16 = 24;
}

/// Codec id 4 = Opus, in the top 3 bits of a voice packet's first byte.
const CODEC_OPUS: u8 = 4;
/// Bit 13 of the payload-length varint marks the last frame of a talk spurt.
const TERMINATOR_BIT: i64 = 0x2000;
const LENGTH_MASK: i64 = 0x1fff;

/// The largest payload a peer may declare (`MAX_MESSAGE_BYTES`).
pub const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;

/// One whole frame: `[type][len][payload]`.
pub fn frame(ty: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + payload.len());
    out.extend_from_slice(&ty.to_be_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

/// A complete message of the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Message type id.
    pub ty: u16,
    /// Payload bytes.
    pub payload: Vec<u8>,
}

/// The stream declared an implausible length: a hostile or desynchronised peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("oversized message")]
pub struct Oversized;

/// Reassembles the length-prefixed message stream. TCP hands over arbitrary chunks, so a message
/// may arrive in pieces or several may share one chunk.
#[derive(Debug)]
pub struct FrameReader {
    buf: Vec<u8>,
    max: usize,
}

impl FrameReader {
    /// A reader that refuses a declared length above `max_message_bytes`.
    pub fn new(max_message_bytes: usize) -> Self {
        Self {
            buf: Vec::new(),
            max: max_message_bytes,
        }
    }

    /// Consumes a chunk and returns the messages it completed. Fails when the stream declares an
    /// implausible length (checked as soon as the header is in, before the payload has arrived);
    /// the caller drops the connection.
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<Frame>, Oversized> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        let mut pos = 0usize;
        loop {
            let rest = &self.buf[pos..];
            if rest.len() < 6 {
                break;
            }
            let ty = u16::from_be_bytes([rest[0], rest[1]]);
            let len = u32::from_be_bytes([rest[2], rest[3], rest[4], rest[5]]) as usize;
            if len > self.max {
                return Err(Oversized);
            }
            if rest.len() < 6 + len {
                break;
            }
            out.push(Frame {
                ty,
                payload: rest[6..6 + len].to_vec(),
            });
            pos += 6 + len;
        }
        self.buf.drain(..pos);
        Ok(out)
    }
}

// ---- outgoing control messages --------------------------------------------------------------------

/// Announces 1.4.0, the version whose features this client speaks: Murmur gates ChannelListener
/// ("place an ear") on a client reporting at least 1.4.0 and strips the listening fields from the
/// UserState it sends to anything older; 1.5 switches to the protobuf voice format, which this
/// client does not read. Deliberately no `version_v2` (field 5).
pub fn encode_version(release: &str, os: &str, os_version: &str) -> Vec<u8> {
    Writer::new()
        .varint(1, 0x0001_0400)
        .string(2, release)
        .string(3, os)
        .string(4, os_version)
        .finish()
}

/// `Authenticate`: username and password are always written (possibly empty), `opus` is true.
pub fn encode_authenticate(username: &str, password: &str, tokens: &[String]) -> Vec<u8> {
    let mut w = Writer::new().string(1, username).string(2, password);
    for t in tokens {
        w = w.string(3, t);
    }
    w.bool(5, true).finish()
}

/// `Ping` with the wall-clock timestamp in milliseconds.
pub fn encode_ping(timestamp_ms: u64) -> Vec<u8> {
    Writer::new().uvarint(1, timestamp_ms).finish()
}

/// What a `UserState` we send may carry; only the present fields are written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserStatePatch {
    /// Our own session.
    pub session: Option<u32>,
    /// Channel to move to.
    pub channel_id: Option<u32>,
    /// Self mute.
    pub self_mute: Option<bool>,
    /// Self deafen.
    pub self_deaf: Option<bool>,
    /// 0 requests self-registration on the server.
    pub user_id: Option<u32>,
    /// Channels to start listening to without leaving ours (Mumble 1.4's ChannelListener).
    pub listen_add: Vec<u32>,
    /// Channels to stop listening to.
    pub listen_remove: Vec<u32>,
}

/// `UserState`, fields in the original's order: session, user_id, channel_id, self_mute,
/// self_deaf, listening_channel_add, listening_channel_remove.
pub fn encode_user_state(p: &UserStatePatch) -> Vec<u8> {
    let mut w = Writer::new();
    if let Some(v) = p.session {
        w = w.uvarint(1, u64::from(v));
    }
    if let Some(v) = p.user_id {
        w = w.uvarint(4, u64::from(v));
    }
    if let Some(v) = p.channel_id {
        w = w.uvarint(5, u64::from(v));
    }
    if let Some(v) = p.self_mute {
        w = w.bool(9, v);
    }
    if let Some(v) = p.self_deaf {
        w = w.bool(10, v);
    }
    for id in &p.listen_add {
        w = w.uvarint(21, u64::from(*id));
    }
    for id in &p.listen_remove {
        w = w.uvarint(22, u64::from(*id));
    }
    w.finish()
}

/// `PermissionQuery` for one channel.
pub fn encode_permission_query(channel_id: u32) -> Vec<u8> {
    Writer::new().uvarint(1, u64::from(channel_id)).finish()
}

/// `TextMessage` to one channel.
pub fn encode_text_message(channel_id: u32, message: &str) -> Vec<u8> {
    Writer::new()
        .uvarint(3, u64::from(channel_id))
        .string(5, message)
        .finish()
}

// ---- incoming control messages --------------------------------------------------------------------

fn reject_reason(ty: u32) -> Option<&'static str> {
    Some(match ty {
        0 => "no reason given",
        1 => "unsupported client version",
        2 => "that name is already taken on the server",
        3 => "invalid username",
        4 => "wrong user password",
        5 => "wrong server password",
        6 => "a user with this certificate is already connected",
        7 => "the server does not allow this certificate",
        8 => "the server requires a certificate",
        9 => "you are banned from this server",
        _ => return None,
    })
}

/// `Reject`: the type and the text to show (`reason` if given, else by type).
pub fn decode_reject(payload: &[u8]) -> (u32, String) {
    let f = pb::read(payload);
    let ty = f.u32(1);
    let reason = f.str(2, "");
    let text = if reason.is_empty() {
        reject_reason(ty)
            .unwrap_or("connection rejected")
            .to_owned()
    } else {
        reason
    };
    (ty, text)
}

/// `ServerSync`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSync {
    /// Our session id (a missing field reads as 0).
    pub session: u32,
    /// Welcome text.
    pub welcome: String,
    /// Our permissions in the channel we land in, when the server sent them.
    pub permissions: Option<u32>,
}

/// Decodes `ServerSync`; field 2 (`max_bandwidth`) is not read.
pub fn decode_server_sync(payload: &[u8]) -> ServerSync {
    let f = pb::read(payload);
    ServerSync {
        session: f.u32(1),
        welcome: f.str(3, ""),
        permissions: f.u32_opt(4),
    }
}

/// `ChannelState`: every field but the id is optional (absent means unchanged).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelStateMsg {
    /// Channel id (a missing field reads as 0).
    pub id: u32,
    /// Parent channel.
    pub parent: Option<u32>,
    /// Name.
    pub name: Option<String>,
    /// Description (a long one arrives only as a hash, which is never fetched).
    pub description: Option<String>,
    /// Position among siblings.
    pub position: Option<i32>,
}

/// Decodes `ChannelState` (fields 1, 2, 3, 5, 9 only).
pub fn decode_channel_state(payload: &[u8]) -> ChannelStateMsg {
    let f = pb::read(payload);
    ChannelStateMsg {
        id: f.u32(1),
        parent: f.u32_opt(2),
        name: f.str_opt(3),
        description: f.str_opt(5),
        position: f.i32_opt(9),
    }
}

/// `ChannelRemove`.
pub fn decode_channel_remove(payload: &[u8]) -> u32 {
    pb::read(payload).u32(1)
}

/// `UserState`: every scalar is optional (absent means unchanged).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserStateMsg {
    /// Session id.
    pub session: u32,
    /// Display name.
    pub name: Option<String>,
    /// Registered account id.
    pub user_id: Option<u32>,
    /// Channel.
    pub channel_id: Option<u32>,
    /// Muted by an admin.
    pub mute: Option<bool>,
    /// Deafened by an admin.
    pub deaf: Option<bool>,
    /// Suppressed.
    pub suppress: Option<bool>,
    /// Self mute.
    pub self_mute: Option<bool>,
    /// Self deaf.
    pub self_deaf: Option<bool>,
    /// Ears placed: a DELTA on whatever the user already listened to.
    pub listen_add: Vec<u32>,
    /// Ears removed.
    pub listen_remove: Vec<u32>,
}

/// Decodes `UserState`.
pub fn decode_user_state(payload: &[u8]) -> UserStateMsg {
    let f = pb::read(payload);
    UserStateMsg {
        session: f.u32(1),
        name: f.str_opt(3),
        user_id: f.u32_opt(4),
        channel_id: f.u32_opt(5),
        mute: f.bool_opt(6),
        deaf: f.bool_opt(7),
        suppress: f.bool_opt(8),
        self_mute: f.bool_opt(9),
        self_deaf: f.bool_opt(10),
        listen_add: f.u32s(21),
        listen_remove: f.u32s(22),
    }
}

/// `PermissionQuery` (an answer, or the unsolicited flush Murmur sends when an ACL changes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionQueryMsg {
    /// Absent on a flush: which is why it is optional rather than 0, the root channel.
    pub channel_id: Option<u32>,
    /// The ACL bitfield.
    pub permissions: Option<u32>,
    /// Every cached answer is stale.
    pub flush: bool,
}

/// Decodes `PermissionQuery`.
pub fn decode_permission_query(payload: &[u8]) -> PermissionQueryMsg {
    let f = pb::read(payload);
    PermissionQueryMsg {
        channel_id: f.u32_opt(1),
        permissions: f.u32_opt(2),
        flush: f.bool(3, false),
    }
}

/// `UserRemove`: the session and the (unused) reason.
pub fn decode_user_remove(payload: &[u8]) -> (u32, String) {
    let f = pb::read(payload);
    (f.u32(1), f.str(3, ""))
}

/// `TextMessage`: the actor and the message.
pub fn decode_text_message(payload: &[u8]) -> (u32, String) {
    let f = pb::read(payload);
    (f.u32(1), f.str(5, ""))
}

/// `PermissionDenied`: field 4 if non-empty, else `permission denied (type N)`.
pub fn decode_permission_denied(payload: &[u8]) -> String {
    let f = pb::read(payload);
    let reason = f.str(4, "");
    if reason.is_empty() {
        format!("permission denied (type {})", f.num(5, 0.0) as u64)
    } else {
        reason
    }
}

/// `CodecVersion`: whether Opus is still in use (default true when absent).
pub fn decode_codec_version(payload: &[u8]) -> bool {
    pb::read(payload).bool(4, true)
}

// ---- voice packets -------------------------------------------------------------------------------

/// Builds the legacy voice packet tunnelled over TCP: header `0x80` (Opus, target 0 = normal
/// talk), the sequence, `(len & 0x1FFF) | terminator<<13`, then the Opus bytes. No session id, no
/// positional data.
pub fn pack_audio(seq: u32, opus: &[u8], terminator: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + opus.len());
    out.push(CODEC_OPUS << 5);
    varint::encode_into(u64::from(seq), &mut out);
    let len = (opus.len() as i64) | if terminator { TERMINATOR_BIT } else { 0 };
    varint::encode_into(len as u64, &mut out);
    out.extend_from_slice(opus);
    out
}

/// A tunnelled voice packet from the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingAudio {
    /// The speaker.
    pub session: u32,
    /// Sequence number (10 ms units).
    pub sequence: u32,
    /// Opus bytes (empty for a bare terminator).
    pub opus: Vec<u8>,
    /// The last frame of a talk spurt.
    pub terminator: bool,
}

/// Parses a tunnelled voice packet. `None` for a non-Opus codec (ancient CELT/Speex clients) or
/// truncated data: both mean "drop this packet". Trailing positional-audio floats are ignored and
/// the length uses only its low 13 bits.
pub fn unpack_audio(buf: &[u8]) -> Option<IncomingAudio> {
    let first = *buf.first()?;
    if first >> 5 != CODEC_OPUS {
        return None;
    }
    let (session, next) = varint::read(buf, 1).ok()?;
    let (sequence, next) = varint::read(buf, next).ok()?;
    let (header, start) = varint::read(buf, next).ok()?;
    let len = (header & LENGTH_MASK) as usize;
    if start + len > buf.len() {
        return None;
    }
    Some(IncomingAudio {
        session: session as u32,
        sequence: sequence as u32,
        opus: buf[start..start + len].to_vec(),
        terminator: header & TERMINATOR_BIT != 0,
    })
}

/// Folds a `UserState`'s listen delta into the set the user already had. The previous set comes
/// back untouched when nothing changed. The delta is the whole subtlety of ChannelListener: getting
/// it wrong looks like an ear that silently un-places itself on the next unrelated state change.
/// Order is a JavaScript `Set`'s: insertion order, a re-added member keeps its place.
pub fn apply_listening(current: &[u32], add: &[u32], remove: &[u32]) -> Vec<u32> {
    if add.is_empty() && remove.is_empty() {
        return current.to_vec();
    }
    let mut set: Vec<u32> = Vec::with_capacity(current.len() + add.len());
    for &id in current {
        if !set.contains(&id) {
            set.push(id);
        }
    }
    for &id in add {
        if !set.contains(&id) {
            set.push(id);
        }
    }
    set.retain(|id| !remove.contains(id));
    set
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn mumble_05_spec_golden_vectors() {
        assert_eq!(
            hex(&encode_version("pixel-agents", "linux", "44.0.0")),
            "08808804120c706978656c2d6167656e7473 1a056c696e7578 220634342e302e30".replace(' ', "")
        );
        assert_eq!(
            hex(&encode_authenticate("player", "", &[])),
            "0a06706c61796572 1200 2801".replace(' ', "")
        );
        assert_eq!(hex(&encode_ping(1_700_000_000_000)), "0880d095ffbc31");
        assert_eq!(hex(&encode_permission_query(12)), "080c");
        assert_eq!(hex(&encode_text_message(3, "hi")), "18032a026869");
        let us = |p: UserStatePatch| hex(&encode_user_state(&p));
        assert_eq!(
            us(UserStatePatch {
                session: Some(42),
                channel_id: Some(7),
                ..Default::default()
            }),
            "082a2807"
        );
        assert_eq!(
            us(UserStatePatch {
                session: Some(42),
                self_mute: Some(true),
                self_deaf: Some(false),
                ..Default::default()
            }),
            "082a48015000"
        );
        assert_eq!(
            us(UserStatePatch {
                session: Some(42),
                user_id: Some(0),
                ..Default::default()
            }),
            "082a2000"
        );
        assert_eq!(
            us(UserStatePatch {
                session: Some(42),
                listen_add: vec![3],
                ..Default::default()
            }),
            "082aa80103"
        );
        assert_eq!(
            us(UserStatePatch {
                session: Some(42),
                listen_remove: vec![3],
                ..Default::default()
            }),
            "082ab00103"
        );
        assert_eq!(hex(&frame(msg::PING, &[0x08, 0x05])), "0003000000020805");
    }

    #[test]
    fn mumble_30_voice_packets() {
        assert_eq!(hex(&pack_audio(0, &[0xaa, 0xbb], false)), "800002aabb");
        assert_eq!(hex(&pack_audio(2, &[0xaa], false)), "800201aa");
        assert_eq!(hex(&pack_audio(4, &[], true)), "8004a000");
        let a = unpack_audio(&[0x80, 0x05, 0x04, 0xa0, 0x00]).unwrap();
        assert_eq!(
            (a.session, a.sequence, a.terminator, a.opus.len()),
            (5, 4, true, 0)
        );
        let b = unpack_audio(&[0x80, 0x05, 0x04, 0x02, 0x11, 0x22, 0x01, 0x02]).unwrap();
        assert_eq!(b.opus, vec![0x11, 0x22]);
        assert!(!b.terminator);
        assert!(unpack_audio(&[]).is_none());
        assert!(
            unpack_audio(&[0x00, 0x05, 0x04, 0x00]).is_none(),
            "not Opus"
        );
        assert!(
            unpack_audio(&[0x80, 0x05, 0x04, 0x05, 0x01]).is_none(),
            "length past the end"
        );
    }

    #[test]
    fn frame_reader_reassembles_at_every_split() {
        let mut stream = frame(3, &[1, 2, 3]);
        stream.extend(frame(1, &[]));
        stream.extend(frame(9, &[9; 40]));
        for split in 0..=stream.len() {
            let mut r = FrameReader::new(1024);
            let mut got = r.push(&stream[..split]).unwrap();
            got.extend(r.push(&stream[split..]).unwrap());
            assert_eq!(got.len(), 3, "split {split}");
            assert_eq!(got[2].payload.len(), 40);
        }
        let mut r = FrameReader::new(1024);
        let mut n = 0;
        for b in &stream {
            n += r.push(&[*b]).unwrap().len();
        }
        assert_eq!(n, 3);
        let mut r = FrameReader::new(8);
        assert_eq!(r.push(&[0, 1, 0, 0, 0, 9]), Err(Oversized));
    }

    #[test]
    fn mumble_16_listening_delta() {
        assert_eq!(apply_listening(&[], &[], &[]), Vec::<u32>::new());
        assert_eq!(apply_listening(&[1, 2], &[], &[]), vec![1, 2]);
        assert_eq!(apply_listening(&[1], &[2, 1], &[]), vec![1, 2]);
        assert_eq!(apply_listening(&[1, 2, 3], &[], &[2]), vec![1, 3]);
        assert_eq!(apply_listening(&[1], &[3], &[3]), vec![1]);
    }

    #[test]
    fn mumble_11_reject_texts() {
        assert_eq!(decode_reject(&[0x08, 0x04]).1, "wrong user password");
        assert_eq!(decode_reject(&[0x08, 0x63]).1, "connection rejected");
        assert_eq!(decode_reject(&[0x08, 0x04, 0x12, 0x02, b'o', b'k']).1, "ok");
        assert_eq!(
            decode_permission_denied(&[0x28, 0x01]),
            "permission denied (type 1)"
        );
    }
}
