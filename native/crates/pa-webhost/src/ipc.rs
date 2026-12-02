//! IPC messages (length-prefixed JSON over an interprocess local socket). This is a COPY of
//! `pa-arcade/src/lib.rs`'s `ipc` module (A2: no Cargo dependency between the two); the shared
//! fixtures in `ipc-fixtures/` are the contract and both crates test against them.
use serde::{Deserialize, Serialize};

/// Frame cap; longer frames are rejected without panic.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

/// Host → helper.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum HostMsg {
    /// Open a cabinet or an iframe page.
    Open {
        /// `cabinet` or `iframe`.
        kind: String,
        /// Game id or https URL.
        target: String,
        /// Window title.
        title: String,
    },
    /// Game content for the custom protocol, by path.
    Content {
        /// Request id.
        id: u64,
        /// Path.
        path: String,
        /// HTTP-like status.
        status: u16,
        /// Body, base64.
        body_b64: String,
        /// More `Content` frames with the same `id` follow, and their bodies continue this one
        /// (the answer would not fit one 16 MiB frame). The last frame has `more: false` and
        /// carries the `status`; earlier frames' `status` is ignored. Absent on the wire when
        /// false, so a single-frame answer is byte-identical to the original contract.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        more: bool,
    },
    /// Ask for a save snapshot.
    SaveSnapshotRequest {
        /// Request id.
        id: u64,
    },
    /// Networked launch (`arcadeLaunch`, verbatim JSON).
    Launch {
        /// The server's launch payload.
        launch: serde_json::Value,
    },
    /// Close the window and exit.
    Close,
}

/// Helper → host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum HelperMsg {
    /// Status text per lifecycle event (ARCADE-24).
    Status {
        /// Text.
        text: String,
    },
    /// A save snapshot (ZIP), base64.
    SaveSnapshot {
        /// Request id.
        id: u64,
        /// Bytes, base64.
        data_b64: String,
    },
    /// Content requested by the page.
    ContentRequest {
        /// Request id.
        id: u64,
        /// Path.
        path: String,
    },
    /// The window was closed by the user.
    Closed,
    /// Fatal error (e.g. WebKitGTK missing).
    Error {
        /// Message.
        message: String,
    },
}

/// `[u32 LE len][json]`.
pub fn encode_frame<T: Serialize>(msg: &T) -> Vec<u8> {
    let json = serde_json::to_vec(msg).expect("IPC messages always serialise");
    let mut out = Vec::with_capacity(4 + json.len());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out
}

/// Frame errors.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FrameError {
    /// Need more bytes.
    #[error("incomplete")]
    Incomplete,
    /// Over [`MAX_FRAME`].
    #[error("frame too long: {0}")]
    TooLong(usize),
    /// Bad JSON.
    #[error("malformed: {0}")]
    Malformed(String),
}

/// Decodes one frame from the front of `buf`; returns the message and bytes consumed.
pub fn decode_frame<T: for<'de> Deserialize<'de>>(buf: &[u8]) -> Result<(T, usize), FrameError> {
    if buf.len() < 4 {
        return Err(FrameError::Incomplete);
    }
    let len = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len > MAX_FRAME {
        return Err(FrameError::TooLong(len));
    }
    if buf.len() < 4 + len {
        return Err(FrameError::Incomplete);
    }
    let v = serde_json::from_slice(&buf[4..4 + len])
        .map_err(|e| FrameError::Malformed(e.to_string()))?;
    Ok((v, 4 + len))
}

/// Page -> helper (`window.ipc.postMessage(JSON)`), tagged by `t`. Never leaves the helper: the
/// helper turns these into [`HelperMsg`]s (or acts on them) after bounding them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum PageMsg {
    /// The page's script is up and `window.__pa.onHost` exists.
    Ready,
    /// A status text (cabinet).
    Status {
        /// Text.
        text: String,
    },
    /// A changes snapshot; id 0 is the closing snapshot nobody asked for.
    SaveSnapshot {
        /// Request id (0 = closing).
        id: u64,
        /// Bytes, base64; empty means "no changes".
        data_b64: String,
    },
    /// The user (or the host) is closing: hide the window now, the tail may take a moment.
    Leaving,
    /// The tail is done; the process may exit.
    Closed,
    /// The Fullscreen button.
    Fullscreen,
    /// The page cannot continue.
    Error {
        /// Message.
        message: String,
    },
}

/// Why reading a frame from a stream stopped.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// The peer closed (at a frame boundary, or in the middle of one).
    #[error("stream closed")]
    Closed,
    /// A length over [`MAX_FRAME`]: the stream cannot be resynchronised.
    #[error("frame too long: {0}")]
    TooLong(usize),
    /// The socket failed.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Reads one frame from a blocking stream. `Ok(Err(..))` is a frame that arrived whole but is not
/// a message (skip it, the stream is still in step); `Err` ends the stream.
pub fn read_frame<T: for<'de> Deserialize<'de>, R: std::io::Read>(
    r: &mut R,
) -> Result<Result<T, FrameError>, ReadError> {
    let mut head = [0u8; 4];
    match r.read_exact(&mut head) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Err(ReadError::Closed),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_le_bytes(head) as usize;
    if len > MAX_FRAME {
        return Err(ReadError::TooLong(len));
    }
    let mut body = vec![0u8; len];
    match r.read_exact(&mut body) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Err(ReadError::Closed),
        Err(e) => return Err(e.into()),
    }
    Ok(serde_json::from_slice(&body).map_err(|e| FrameError::Malformed(e.to_string())))
}

/// Writes one frame and flushes. A message over [`MAX_FRAME`] is refused rather than sent.
pub fn write_frame<T: Serialize, W: std::io::Write>(w: &mut W, msg: &T) -> std::io::Result<()> {
    let json = serde_json::to_vec(msg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    if json.len() > MAX_FRAME {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "frame too long",
        ));
    }
    let mut out = Vec::with_capacity(4 + json.len());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    w.write_all(&out)?;
    w.flush()
}

/// The most a multi-frame `Content` body may add up to.
pub const MAX_CONTENT_TOTAL: usize = 256 * 1024 * 1024;

/// What [`Parts::push`] decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Part {
    /// More frames are expected (or the request is gone): nothing to answer yet.
    Wait,
    /// The answer is complete: the joined body, or `None` when it was not valid base64 or too big.
    Done(Option<Vec<u8>>),
}

/// Joins a `Content` body that arrived in several frames, in order, per request id.
#[derive(Debug, Default)]
pub struct Parts(std::collections::HashMap<u64, Vec<u8>>);

impl Parts {
    /// Feeds one `Content` frame. `live` says the request is still waiting for an answer; a
    /// continuation for one that is not is dropped instead of buffered.
    pub fn push(&mut self, id: u64, body_b64: &str, more: bool, live: bool) -> Part {
        use base64::Engine as _;
        let decoded = base64::engine::general_purpose::STANDARD.decode(body_b64.as_bytes());
        let head = self.0.remove(&id);
        let body = match (decoded, head) {
            (Ok(d), Some(mut h)) => {
                h.extend_from_slice(&d);
                Some(h)
            }
            (Ok(d), None) => Some(d),
            (Err(_), _) => None,
        }
        .filter(|b| b.len() <= MAX_CONTENT_TOTAL);
        if more {
            if let (Some(b), true) = (body, live) {
                self.0.insert(id, b);
            }
            Part::Wait
        } else {
            Part::Done(body)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixtures_round_trip_byte_identically() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ipc-fixtures");
        let mut n = 0;
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if !name.ends_with(".json") {
                continue;
            }
            let bytes = std::fs::read(&p).unwrap();
            let again = if name.starts_with("host-") {
                serde_json::to_vec(&serde_json::from_slice::<HostMsg>(&bytes).unwrap()).unwrap()
            } else {
                serde_json::to_vec(&serde_json::from_slice::<HelperMsg>(&bytes).unwrap()).unwrap()
            };
            assert_eq!(again, bytes, "{name}");
            if name.starts_with("host-") {
                let m: HostMsg = serde_json::from_slice(&bytes).unwrap();
                let framed = encode_frame(&m);
                assert_eq!(&framed[4..], &bytes[..], "{name}: frame body");
                assert_eq!(decode_frame::<HostMsg>(&framed).unwrap(), (m, framed.len()));
            }
            n += 1;
        }
        assert!(n >= 11);
    }

    #[test]
    fn malformed_and_over_long_frames_are_rejected() {
        let mut big = u32::MAX.to_le_bytes().to_vec();
        big.push(b'{');
        assert!(matches!(
            decode_frame::<HostMsg>(&big),
            Err(FrameError::TooLong(_))
        ));
        let mut bad = 3u32.to_le_bytes().to_vec();
        bad.extend_from_slice(b"{x}");
        assert!(matches!(
            decode_frame::<HostMsg>(&bad),
            Err(FrameError::Malformed(_))
        ));
    }

    #[test]
    fn helper_fixtures_frame_and_decode_too() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ipc-fixtures");
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if !name.starts_with("helper-") || !name.ends_with(".json") {
                continue;
            }
            let bytes = std::fs::read(&p).unwrap();
            let m: HelperMsg = serde_json::from_slice(&bytes).unwrap();
            let mut wire = Vec::new();
            write_frame(&mut wire, &m).unwrap();
            assert_eq!(&wire[4..], &bytes[..], "{name}");
            let back: HelperMsg = read_frame(&mut &wire[..]).unwrap().unwrap();
            assert_eq!(back, m);
        }
    }

    #[test]
    fn read_frame_skips_malformed_but_stops_on_over_long_and_eof() {
        let mut wire = Vec::new();
        wire.extend_from_slice(&5u32.to_le_bytes());
        wire.extend_from_slice(b"nope!");
        write_frame(&mut wire, &HostMsg::Close).unwrap();
        let mut r = &wire[..];
        assert!(matches!(
            read_frame::<HostMsg, _>(&mut r).unwrap(),
            Err(FrameError::Malformed(_))
        ));
        assert_eq!(
            read_frame::<HostMsg, _>(&mut r).unwrap().unwrap(),
            HostMsg::Close
        );
        assert!(matches!(
            read_frame::<HostMsg, _>(&mut r),
            Err(ReadError::Closed)
        ));
        let long = (MAX_FRAME as u32 + 1).to_le_bytes();
        assert!(matches!(
            read_frame::<HostMsg, _>(&mut &long[..]),
            Err(ReadError::TooLong(_))
        ));
        // A frame cut short is a closed stream, not a panic.
        let cut = [10u8, 0, 0, 0, b'{'];
        assert!(matches!(
            read_frame::<HostMsg, _>(&mut &cut[..]),
            Err(ReadError::Closed)
        ));
    }

    #[test]
    fn unknown_and_wrongly_typed_messages_are_malformed_not_panics() {
        for body in [
            &br#"{"type":"nope"}"#[..],
            br#"{"type":"open","kind":1,"target":"x","title":"t"}"#,
            br#"{"type":"content","id":-1,"path":"p","status":200,"bodyB64":""}"#,
            br#"[]"#,
            br#"null"#,
            b"\xff\xfe",
        ] {
            let mut f = (body.len() as u32).to_le_bytes().to_vec();
            f.extend_from_slice(body);
            assert!(matches!(
                decode_frame::<HostMsg>(&f),
                Err(FrameError::Malformed(_))
            ));
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic_the_decoder() {
        // A cheap deterministic fuzz: every prefix and a few thousand pseudo-random buffers.
        let mut x: u64 = 0x9e3779b97f4a7c15;
        for _ in 0..4000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let n = (x % 48) as usize;
            let buf: Vec<u8> = (0..n).map(|i| (x >> ((i % 8) * 8)) as u8).collect();
            let _ = decode_frame::<HostMsg>(&buf);
            let _ = decode_frame::<HelperMsg>(&buf);
            let _ = read_frame::<HostMsg, _>(&mut &buf[..]);
        }
    }

    #[test]
    fn page_messages_decode() {
        let m: PageMsg =
            serde_json::from_str(r#"{"t":"saveSnapshot","id":0,"dataB64":"UEs="}"#).unwrap();
        assert_eq!(
            m,
            PageMsg::SaveSnapshot {
                id: 0,
                data_b64: "UEs=".into()
            }
        );
        assert!(serde_json::from_str::<PageMsg>(r#"{"t":"rm -rf"}"#).is_err());
    }

    #[test]
    fn content_parts_join_in_order_and_a_bad_or_orphan_part_does_not_leak() {
        let mut p = Parts::default();
        assert_eq!(p.push(1, "QUJD", true, true), Part::Wait);
        assert_eq!(p.push(1, "REVG", true, true), Part::Wait);
        assert_eq!(p.push(1, "R0g=", false, true), Part::Done(Some(b"ABCDEFGH".to_vec())));
        assert_eq!(p.push(2, "QUJD", false, true), Part::Done(Some(b"ABC".to_vec())));
        // A part whose request is gone is not buffered: the next frame starts afresh.
        assert_eq!(p.push(3, "QUJD", true, false), Part::Wait);
        assert_eq!(p.push(3, "REVG", false, true), Part::Done(Some(b"DEF".to_vec())));
        // Bad base64 mid-way poisons the answer, not the stream.
        assert_eq!(p.push(4, "QUJD", true, true), Part::Wait);
        assert_eq!(p.push(4, "!!", true, true), Part::Wait);
        assert_eq!(p.push(4, "REVG", false, true), Part::Done(Some(b"DEF".to_vec())));
    }
}
