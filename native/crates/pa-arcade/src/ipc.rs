//! The IPC messages between the main process and `pixel-webhost` (length-prefixed JSON over an
//! interprocess local socket). Must stay identical to `pa-webhost/src/ipc.rs`; the committed
//! fixtures in `pa-webhost/ipc-fixtures/` are the contract and both crates test against them.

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

/// The bytes of one frame (`[u32 LE len][json]`). A message over [`MAX_FRAME`] is refused.
pub fn frame_bytes<T: Serialize>(msg: &T) -> std::io::Result<Vec<u8>> {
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
    Ok(out)
}

/// Writes one frame and flushes. A message over [`MAX_FRAME`] is refused rather than sent.
pub fn write_frame<T: Serialize, W: std::io::Write>(w: &mut W, msg: &T) -> std::io::Result<()> {
    w.write_all(&frame_bytes(msg)?)?;
    w.flush()
}
