//! A fake Murmur for the controller tests: an in-memory pipe in place of the socket, the server's
//! half in the test's hands.
#![allow(dead_code)]

use futures_util::future::BoxFuture;
use pa_mumble::dial::{Dialed, Dialer, Target};
use pa_mumble::pb::Writer;
use pa_mumble::protocol::{self as p, FrameReader, msg};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::Instant;

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn fixture(name: &str) -> serde_json::Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

/// `Buffer.from(hex, 'hex')`: a dangling nibble is ignored.
pub fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

pub fn s(v: &serde_json::Value, k: &str) -> String {
    v[k].as_str().unwrap().to_owned()
}

pub fn opt<T: Into<serde_json::Value>>(v: Option<T>) -> serde_json::Value {
    v.map_or(serde_json::Value::Null, Into::into)
}

/// Drops the keys whose value is null: the original's JSON omits an `undefined`.
pub fn compact(v: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match v {
        Value::Object(o) => Value::Object(
            o.into_iter()
                .filter(|(_, x)| !x.is_null())
                .map(|(k, x)| (k, compact(x)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.into_iter().map(compact).collect()),
        other => other,
    }
}

/// A session event in the shape the TypeScript session's `emit` produced it.
pub fn event_json(e: &pa_mumble::session::SessionEvent) -> serde_json::Value {
    use pa_mumble::session::{PermissionsMsg, SessionEvent};
    use serde_json::{Value, json};
    let user = |u: &pa_mumble::User| {
        json!({"session": u.session, "name": u.name, "channel": u.channel, "selfMute": u.self_mute, "selfDeaf": u.self_deaf,
            "mute": u.mute, "deaf": u.deaf, "suppress": u.suppress, "userId": opt(u.user_id), "listening": u.listening})
    };
    let chan = |c: &pa_mumble::Channel| json!({"id": c.id, "parent": c.parent, "name": c.name, "description": opt(c.description.clone()), "position": c.position});
    let (t, data) = match e {
        SessionEvent::Sync(snap) => (
            "sync",
            json!({"session": snap.session, "welcome": opt(snap.welcome.clone()),
                "channels": snap.channels.iter().map(chan).collect::<Vec<_>>(), "users": snap.users.iter().map(user).collect::<Vec<_>>()}),
        ),
        SessionEvent::Channel(c) => ("channel", chan(c)),
        SessionEvent::ChannelRemove(id) => ("channelRemove", json!(id)),
        SessionEvent::User(u) => ("user", user(u)),
        SessionEvent::UserRemove(sn) => ("userRemove", json!(sn)),
        SessionEvent::Audio(a) => (
            "audio",
            json!({"session": a.session, "sequence": a.sequence, "terminator": a.terminator, "opus": hex(&a.opus)}),
        ),
        SessionEvent::Text { actor, message } => {
            ("text", json!({"actor": actor, "message": message}))
        }
        SessionEvent::Permission(r) => ("permission", json!(r)),
        SessionEvent::Permissions(PermissionsMsg {
            channel,
            permissions,
            flush,
        }) => (
            "permissions",
            json!({"channel": opt(*channel), "permissions": opt(*permissions), "flush": flush}),
        ),
        SessionEvent::Rejected(t) => ("rejected", json!(t)),
        SessionEvent::Error(t) => ("error", json!(t)),
        SessionEvent::Close => ("close", Value::Null),
    };
    json!({"t": t, "data": compact(data)})
}

/// The server's end of one connection.
pub struct ServerConn {
    rd: ReadHalf<DuplexStream>,
    wr: WriteHalf<DuplexStream>,
    reader: FrameReader,
    queued: VecDeque<(u16, Vec<u8>)>,
    /// Every frame read so far.
    pub seen: Vec<(u16, Vec<u8>)>,
    /// The target the client dialled.
    pub target: Target,
}

impl ServerConn {
    /// The next frame, or `None` when the client closed.
    pub async fn next(&mut self) -> Option<(u16, Vec<u8>)> {
        loop {
            if let Some(f) = self.queued.pop_front() {
                self.seen.push(f.clone());
                return Some(f);
            }
            let mut buf = [0u8; 8192];
            let n = self.rd.read(&mut buf).await.ok()?;
            if n == 0 {
                return None;
            }
            for fr in self.reader.push(&buf[..n]).ok()? {
                self.queued.push_back((fr.ty, fr.payload));
            }
        }
    }

    /// Frames until the client has been quiet for `quiet`, or closed.
    pub async fn drain(&mut self, quiet: Duration) -> Vec<(u16, Vec<u8>)> {
        let mut out = Vec::new();
        while let Ok(Some(f)) = tokio::time::timeout(quiet, self.next()).await {
            out.push(f);
        }
        out
    }

    /// Reads until a frame of type `ty` arrives (and returns it), up to `limit`.
    pub async fn until(&mut self, ty: u16, limit: Duration) -> Option<Vec<u8>> {
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match tokio::time::timeout(left, self.next()).await {
                Ok(Some((t, payload))) if t == ty => return Some(payload),
                Ok(Some(_)) => {}
                _ => return None,
            }
        }
    }

    /// Writes one frame.
    pub async fn send(&mut self, ty: u16, payload: &[u8]) {
        self.wr.write_all(&p::frame(ty, payload)).await.unwrap();
        self.wr.flush().await.unwrap();
    }

    /// Reads Version and Authenticate and checks them.
    pub async fn expect_handshake(&mut self) {
        let (t0, v) = self.next().await.expect("Version");
        let (t1, a) = self.next().await.expect("Authenticate");
        assert_eq!((t0, t1), (msg::VERSION, msg::AUTHENTICATE));
        assert_eq!(&v[..4], &[0x08, 0x80, 0x88, 0x04], "version 1.4.0");
        assert!(a.ends_with(&[0x28, 0x01]), "opus = true");
    }

    /// The client closed its end (frames still in the pipe are read past).
    pub async fn closed(&mut self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match tokio::time::timeout(left, self.next()).await {
                Ok(None) => return true,
                Ok(Some(_)) => {}
                Err(_) => return false,
            }
        }
    }
}

/// Hands out in-memory connections, and can be told to refuse the next few.
pub struct FakeDialer {
    tx: UnboundedSender<ServerConn>,
    plan: Mutex<VecDeque<Option<String>>>,
    pub dials: Mutex<Vec<Instant>>,
    pub leaf: Vec<u8>,
}

impl FakeDialer {
    pub fn new(leaf: &[u8]) -> (Arc<FakeDialer>, UnboundedReceiver<ServerConn>) {
        let (tx, rx) = unbounded_channel();
        (
            Arc::new(FakeDialer {
                tx,
                plan: Mutex::default(),
                dials: Mutex::default(),
                leaf: leaf.to_vec(),
            }),
            rx,
        )
    }

    /// The next dials fail with these texts (`None` = succeed), in order.
    pub fn plan(&self, outcomes: impl IntoIterator<Item = Option<String>>) {
        self.plan.lock().unwrap().extend(outcomes);
    }

    pub fn dial_count(&self) -> usize {
        self.dials.lock().unwrap().len()
    }
}

impl Dialer for FakeDialer {
    fn dial(&self, target: &Target) -> BoxFuture<'static, Result<Dialed, String>> {
        self.dials.lock().unwrap().push(Instant::now());
        let outcome = self.plan.lock().unwrap().pop_front().flatten();
        let tx = self.tx.clone();
        let leaf = self.leaf.clone();
        let target = target.clone();
        Box::pin(async move {
            if let Some(e) = outcome {
                return Err(e);
            }
            let (client, server) = tokio::io::duplex(1 << 20);
            let (rd, wr) = tokio::io::split(server);
            let _ = tx.send(ServerConn {
                rd,
                wr,
                reader: FrameReader::new(1 << 24),
                queued: VecDeque::new(),
                seen: Vec::new(),
                target,
            });
            Ok(Dialed {
                stream: Box::new(client),
                leaf_der: Some(leaf),
            })
        })
    }
}

/// Protobuf builders for the server's messages.
pub fn chan(id: u32, parent: u32, name: &str, position: u32) -> (u16, Vec<u8>) {
    (
        msg::CHANNEL_STATE,
        Writer::new()
            .uvarint(1, id.into())
            .uvarint(2, parent.into())
            .string(3, name)
            .uvarint(9, position.into())
            .finish(),
    )
}

pub fn user(session: u32, name: &str, channel: u32) -> (u16, Vec<u8>) {
    (
        msg::USER_STATE,
        Writer::new()
            .uvarint(1, session.into())
            .string(3, name)
            .uvarint(5, channel.into())
            .finish(),
    )
}

pub fn sync(session: u32, welcome: &str, perms: Option<u32>) -> (u16, Vec<u8>) {
    let mut w = Writer::new().uvarint(1, session.into()).string(3, welcome);
    if let Some(p) = perms {
        w = w.uvarint(4, p.into());
    }
    (msg::SERVER_SYNC, w.finish())
}

/// A Mumble varint, for building voice packets by hand.
pub fn varint(v: u64) -> Vec<u8> {
    pa_mumble::varint::encode(v)
}

/// A voice packet as the SERVER sends it: header, speaker, sequence, length, opus.
pub fn incoming_voice(session: u32, seq: u32, opus: &[u8], terminator: bool) -> Vec<u8> {
    let mut out = vec![0x80];
    out.extend(varint(session.into()));
    out.extend(varint(seq.into()));
    out.extend(varint(
        opus.len() as u64 | if terminator { 0x2000 } else { 0 },
    ));
    out.extend_from_slice(opus);
    out
}

/// Parses a voice packet as the CLIENT sends it: `(sequence, opus, terminator)`.
pub fn parse_outgoing_voice(payload: &[u8]) -> (u32, Vec<u8>, bool) {
    assert_eq!(payload[0], 0x80, "Opus, normal talk");
    let (seq, next) = pa_mumble::varint::read(payload, 1).unwrap();
    let (len, start) = pa_mumble::varint::read(payload, next).unwrap();
    let n = (len & 0x1fff) as usize;
    (
        seq as u32,
        payload[start..start + n].to_vec(),
        len & 0x2000 != 0,
    )
}

/// The standard tree: Root(0) > Lobby(1), Games(2) > Chess(3); we are session 7 in Lobby.
pub fn standard_tree(perms: Option<u32>) -> Vec<(u16, Vec<u8>)> {
    vec![
        chan(0, 0, "Root", 0),
        chan(1, 0, "Lobby", 0),
        chan(2, 0, "Games", 3),
        chan(3, 2, "Chess", 1),
        user(7, "me", 1),
        user(8, "alice", 3),
        sync(7, "Welcome", perms),
    ]
}
