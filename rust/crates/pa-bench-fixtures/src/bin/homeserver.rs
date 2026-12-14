//! A fixture Matrix homeserver for `scripts/rust-bench.sh`, in its OWN process so that its memory and
//! CPU are never counted as the client's. Adapted from `native/crates/pa-app/examples/mock_homeserver.rs`.
//!
//! The bench measures what a signed-in client costs, so the homeserver must hold requests the way a
//! real one does: `/sync` with a `since` token and a `timeout` is answered when the timeout runs
//! out (or earlier, when there is an event), not at once. It is a hand-rolled HTTP/1.1 server on
//! `tokio`: plain HTTP on 127.0.0.1, JSON bodies, keep-alive, no TLS.
//!
//! ```text
//! bench-homeserver [--port N] [--rooms N] [--messages N] [--sync-limit N] [--encrypted-every N]
//!                  [--hold SECS] [--message-every SECS] [--log]
//! bench-homeserver --profile real [--rooms N] [--dms N] [--invites N] [--users N] [--history N]
//!                  [--encrypted-pct N] [--image-pct N] [--max-members N] [--devices N] [--seed N] [...]
//! ```
//!
//! `--profile real` replaces the generated rooms with the account of `real/mod.rs` (a few hundred rooms
//! with members, avatars, pictures, history, signed device keys, push rules, presence); `--hold`,
//! `--message-every`, `--port` and `--log` still apply, `--messages` and `--encrypted-every` do not.
//!
//! * `--port` listens there (default 0: any free port). The first line on stdout is
//!   `listening 127.0.0.1:<port>`; the script reads it.
//! * `--rooms` joined rooms in the first `/sync` (default 40; every fourth is a direct chat), each
//!   with `--messages` timeline events in its history (default 250, which a real account holds after
//!   a while).
//! * `--sync-limit` how many of them the first `/sync` carries, newest last, with `limited: true`
//!   when there are more: a real homeserver applies the client's own filter (`timeline.limit`, 20 in
//!   `pa-matrix`) and does not send the whole history (default 20). Without it a room cost the client
//!   twelve times the events it holds on a real server.
//! * `--encrypted-every N` makes every N-th room (not a direct chat) an encrypted one (default 4): its state
//!   carries `m.room.encryption` and its timeline is `m.room.encrypted` events the client holds no
//!   keys for, as an account does for history from before its device existed.
//! * `--hold` the longest a long poll is held, in seconds (default 30, which is also matrix-sdk's
//!   own sync timeout, so a poll ends when the client asks it to).
//! * `--message-every` a new message from `@bob` in the first room every that many seconds; the poll
//!   that is waiting returns with it at once, as a real server does (default 20; 0: never).
//! * `--log` prints every request and its status on stderr, to find a route the client needs that
//!   this does not answer.
//!
//! Anything unknown answers `404 M_NOT_FOUND` for a GET and `200 {}` for a write: the client treats
//! the first as "nothing there" and the second as done. Every login succeeds as `@alice:localhost`.
#![allow(clippy::print_stdout, clippy::print_stderr, missing_docs)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[path = "../real/mod.rs"]
mod real;

const ME: &str = "@alice:localhost";
const BOB: &str = "@bob:localhost";
const CAROL: &str = "@carol:localhost";
const BASE_TS: u64 = 1_764_000_000_000;

struct Cfg {
    rooms: usize,
    messages: usize,
    sync_limit: usize,
    encrypted_every: usize,
    hold: Duration,
    message_every: Option<Duration>,
    log: bool,
    real: Option<Arc<real::Real>>,
}

struct Shared {
    cfg: Cfg,
    started: Instant,
    /// Messages delivered by the periodic source so far.
    live_messages: AtomicU64,
    /// Polls answered, for the log.
    polls: AtomicU64,
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let num = |n: &str, d: u64| arg(&args, n).and_then(|v| v.parse().ok()).unwrap_or(d);
    let cfg = Cfg {
        rooms: num("--rooms", 40) as usize,
        messages: num("--messages", 250) as usize,
        sync_limit: num("--sync-limit", 20) as usize,
        encrypted_every: num("--encrypted-every", 4) as usize,
        hold: Duration::from_secs(num("--hold", 30)),
        message_every: match num("--message-every", 20) {
            0 => None,
            s => Some(Duration::from_secs(s)),
        },
        log: args.iter().any(|a| a == "--log"),
        real: (arg(&args, "--profile").as_deref() == Some("real")).then(|| real::Real::new(real::Cfg::from_args(&args))),
    };
    let listener = TcpListener::bind(("127.0.0.1", num("--port", 0) as u16))
        .await
        .expect("bind");
    println!("listening {}", listener.local_addr().expect("addr"));
    let shared = Arc::new(Shared {
        cfg,
        started: Instant::now(),
        live_messages: AtomicU64::new(0),
        polls: AtomicU64::new(0),
    });
    loop {
        let Ok((tcp, _)) = listener.accept().await else {
            continue;
        };
        let _ = tcp.set_nodelay(true);
        let shared = shared.clone();
        tokio::spawn(async move { serve(tcp, shared).await });
    }
}

struct Request {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn q(&self, k: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }
}

/// Reads one request (headers and a body, which is discarded), or `None` when the peer is gone.
async fn read_request(tcp: &mut TcpStream, buf: &mut Vec<u8>) -> Option<Request> {
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        let mut chunk = [0u8; 8192];
        let n = tcp.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_owned();
    let target = first.next()?.to_owned();
    let (mut length, mut chunked) = (0usize, false);
    for l in lines {
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" => length = v.trim().parse().unwrap_or(0),
            "transfer-encoding" => chunked = v.to_ascii_lowercase().contains("chunked"),
            _ => {}
        }
    }
    buf.drain(..head_end);
    let mut body = Vec::new();
    if chunked {
        // size CRLF data CRLF ... 0 CRLF CRLF
        loop {
            let line_end = loop {
                if let Some(i) = buf.windows(2).position(|w| w == b"\r\n") {
                    break i;
                }
                let mut chunk = [0u8; 8192];
                let n = tcp.read(&mut chunk).await.ok()?;
                if n == 0 {
                    return None;
                }
                buf.extend_from_slice(&chunk[..n]);
            };
            let size =
                usize::from_str_radix(String::from_utf8_lossy(&buf[..line_end]).trim(), 16).ok()?;
            let total = line_end + 2 + size + 2;
            while buf.len() < total {
                let mut chunk = [0u8; 8192];
                let n = tcp.read(&mut chunk).await.ok()?;
                if n == 0 {
                    return None;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            buf.drain(..total);
            if size == 0 {
                break;
            }
        }
    } else {
        while buf.len() < length {
            let mut chunk = [0u8; 8192];
            let n = tcp.read(&mut chunk).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        body = buf[..length].to_vec();
        buf.drain(..length);
    }
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let query = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (k.to_owned(), v.to_owned())
        })
        .collect();
    Some(Request {
        method,
        path: path.to_owned(),
        query,
        body,
    })
}

async fn serve(mut tcp: TcpStream, shared: Arc<Shared>) {
    let mut buf = Vec::new();
    while let Some(req) = read_request(&mut tcp, &mut buf).await {
        if let Some(real) = &shared.cfg.real
            && let Some((status, ct, body)) = real_route(real, &req, &shared).await
        {
            if shared.cfg.log {
                eprintln!("{} {} -> {status} ({} bytes)", req.method, req.path, body.len());
            }
            let reason = if status == 200 { "OK" } else { "Not Found" };
            let head = format!("HTTP/1.1 {status} {reason}\r\ncontent-type: {ct}\r\ncontent-length: {}\r\n\r\n", body.len());
            if tcp.write_all(head.as_bytes()).await.is_err() || tcp.write_all(&body).await.is_err() {
                return;
            }
            continue;
        }
        let (status, body) = route(&req, &shared).await;
        if shared.cfg.log {
            eprintln!("{} {} -> {status}", req.method, req.path);
        }
        let text = body.to_string();
        let reason = if status == 200 { "OK" } else { "Not Found" };
        let head = format!(
            "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
            text.len()
        );
        if tcp.write_all(head.as_bytes()).await.is_err()
            || tcp.write_all(text.as_bytes()).await.is_err()
        {
            return;
        }
    }
}

fn not_found() -> (u16, Value) {
    (
        404,
        json!({"errcode": "M_NOT_FOUND", "error": "Not found (fixture homeserver)"}),
    )
}

async fn route(req: &Request, shared: &Arc<Shared>) -> (u16, Value) {
    let p = req.path.as_str();
    let get = req.method == "GET";
    if get && p.ends_with("/_matrix/client/versions") {
        return (
            200,
            json!({"versions": ["r0.6.1", "v1.1", "v1.2", "v1.3", "v1.4", "v1.5", "v1.6", "v1.7", "v1.8", "v1.9", "v1.10", "v1.11"],
                   "unstable_features": {}}),
        );
    }
    if p.ends_with("/_matrix/client/v3/login") {
        return if get {
            (200, json!({"flows": [{"type": "m.login.password"}]}))
        } else {
            (
                200,
                json!({"user_id": ME, "access_token": "syt_fixture", "device_id": "FIXTUREDEV"}),
            )
        };
    }
    if p.ends_with("/keys/upload") {
        return (
            200,
            json!({"one_time_key_counts": {"signed_curve25519": 50}}),
        );
    }
    if p.ends_with("/keys/query") {
        return (200, json!({"device_keys": {}, "failures": {}}));
    }
    if p.ends_with("/keys/claim") {
        return (200, json!({"one_time_keys": {}, "failures": {}}));
    }
    if p.ends_with("/filter") && req.method == "POST" {
        return (200, json!({"filter_id": "f1"}));
    }
    if get && p.ends_with("/account/whoami") {
        return (200, json!({"user_id": ME, "device_id": "FIXTUREDEV"}));
    }
    if get && p.ends_with("/capabilities") {
        return (200, json!({"capabilities": {}}));
    }
    if get && p.contains("/profile/") {
        return (200, json!({"displayname": "Alice"}));
    }
    if get && p.ends_with("/pushrules/") {
        return (
            200,
            json!({"global": {"override": [], "content": [], "room": [], "sender": [], "underride": []}}),
        );
    }
    if get && p.ends_with("/devices") {
        return (200, json!({"devices": [{"device_id": "FIXTUREDEV"}]}));
    }
    if get && p.ends_with("/sync") {
        return sync(req, shared).await;
    }
    if get && p.contains("/rooms/") && p.ends_with("/messages") {
        // Older history: the fixture has none beyond the first sync, so the start is reached.
        return (
            200,
            json!({"chunk": [], "start": req.q("from").unwrap_or("p1")}),
        );
    }
    if get && (p.ends_with("/members") || p.ends_with("/joined_members")) {
        return (200, json!({"chunk": [], "joined": {}}));
    }
    if get {
        return not_found();
    }
    (200, json!({}))
}

fn room_id(i: usize) -> String {
    format!("!room{i}:localhost")
}

fn state_event(room: usize, ty: &str, key: &str, sender: &str, content: Value) -> Value {
    json!({"type": ty, "state_key": key, "sender": sender, "content": content,
           "event_id": format!("$st{room}{}{}", ty.replace('.', ""), key.replace(['@', ':'], "")),
           "origin_server_ts": BASE_TS})
}

fn message(room: usize, i: u64, sender: &str, body: &str) -> Value {
    json!({"type": "m.room.message", "sender": sender, "event_id": format!("$r{room}m{i}"),
           "origin_server_ts": BASE_TS + 60_000 * (i + 1),
           "content": {"msgtype": "m.text", "body": body}})
}

/// An `m.room.encrypted` event: the ciphertext is noise of a realistic length, undecryptable.
fn encrypted_message(room: usize, i: u64, sender: &str) -> Value {
    let noise: String = (0..180)
        .map(|k| (b'A' + ((k * 7 + i as usize * 13 + room) % 26) as u8) as char)
        .collect();
    json!({"type": "m.room.encrypted", "sender": sender, "event_id": format!("$r{room}m{i}"),
           "origin_server_ts": BASE_TS + 60_000 * (i + 1),
           "content": {"algorithm": "m.megolm.v1.aes-sha2", "ciphertext": noise,
                       "device_id": "OTHERDEV", "sender_key": "c2VuZGVya2V5Zml4dHVyZQ",
                       "session_id": format!("session{room}")}})
}

fn first_sync(cfg: &Cfg) -> Value {
    let mut join = serde_json::Map::new();
    let mut direct = serde_json::Map::new();
    for r in 0..cfg.rooms {
        let dm = r % 4 == 3;
        let encrypted = !dm && cfg.encrypted_every > 0 && r % cfg.encrypted_every == 1;
        let mut state = vec![
            state_event(
                r,
                "m.room.create",
                "",
                BOB,
                json!({"creator": BOB, "room_version": "11"}),
            ),
            state_event(
                r,
                "m.room.member",
                ME,
                ME,
                json!({"membership": "join", "displayname": "Alice"}),
            ),
            state_event(
                r,
                "m.room.member",
                BOB,
                BOB,
                json!({"membership": "join", "displayname": "Bob"}),
            ),
            state_event(
                r,
                "m.room.power_levels",
                "",
                BOB,
                json!({"users": {BOB: 100}, "users_default": 0}),
            ),
            state_event(
                r,
                "m.room.join_rules",
                "",
                BOB,
                json!({"join_rule": if dm { "invite" } else { "public" }}),
            ),
        ];
        if encrypted {
            state.push(state_event(
                r,
                "m.room.encryption",
                "",
                BOB,
                json!({"algorithm": "m.megolm.v1.aes-sha2", "rotation_period_ms": 604_800_000, "rotation_period_msgs": 100}),
            ));
        }
        if !dm {
            state.push(state_event(
                r,
                "m.room.name",
                "",
                BOB,
                json!({"name": format!("Room {r}")}),
            ));
            state.push(state_event(
                r,
                "m.room.member",
                CAROL,
                CAROL,
                json!({"membership": "join", "displayname": "Carol"}),
            ));
        } else {
            direct.insert(BOB.to_owned(), json!([room_id(r)]));
        }
        let first = cfg.messages.saturating_sub(cfg.sync_limit) as u64;
        let timeline: Vec<Value> = (first..cfg.messages as u64)
            .map(|i| {
                let who = if i % 3 == 0 { ME } else { BOB };
                if encrypted {
                    return encrypted_message(r, i, who);
                }
                message(
                    r,
                    i,
                    who,
                    &format!(
                        "Message {i} in room {r}: the quick brown fox jumps over the lazy dog"
                    ),
                )
            })
            .collect();
        join.insert(
            room_id(r),
            json!({
                "summary": {"m.joined_member_count": if dm { 2 } else { 3 }, "m.invited_member_count": 0,
                            "m.heroes": [BOB]},
                "state": {"events": state},
                "timeline": {"events": timeline, "prev_batch": format!("p{r}"), "limited": first > 0},
                "ephemeral": {"events": []},
                "account_data": {"events": []},
                "unread_notifications": {"highlight_count": 0, "notification_count": if r % 2 == 0 { 2 } else { 0 }},
            }),
        );
    }
    json!({
        "next_batch": "s1",
        "rooms": {"join": join},
        "account_data": {"events": [{"type": "m.direct", "content": direct}]},
        "device_one_time_keys_count": {"signed_curve25519": 50},
        "device_unused_fallback_key_types": ["signed_curve25519"],
    })
}

fn empty_sync(next: u64) -> Value {
    json!({
        "next_batch": format!("s{next}"),
        "device_one_time_keys_count": {"signed_curve25519": 50},
        "device_unused_fallback_key_types": ["signed_curve25519"],
    })
}

async fn sync(req: &Request, shared: &Arc<Shared>) -> (u16, Value) {
    let cfg = &shared.cfg;
    let Some(since) = req.q("since") else {
        return (200, first_sync(cfg));
    };
    let n = since
        .trim_start_matches('s')
        .parse::<u64>()
        .unwrap_or(1)
        .saturating_add(1);
    let asked = Duration::from_millis(
        req.q("timeout")
            .and_then(|t| t.parse().ok())
            .unwrap_or(30_000),
    );
    let mut hold = asked.min(cfg.hold);
    // A new message is due `every` after the last one; the poll that is waiting returns with it.
    let due = cfg.message_every.map(|every| {
        let k = shared.live_messages.load(Ordering::Relaxed) + 1;
        (every * k as u32).saturating_sub(shared.started.elapsed())
    });
    let deliver = due.is_some_and(|d| d <= hold);
    if let Some(d) = due.filter(|d| *d <= hold) {
        hold = d;
    }
    tokio::time::sleep(hold).await;
    shared.polls.fetch_add(1, Ordering::Relaxed);
    if !deliver {
        return (200, empty_sync(n));
    }
    let k = shared.live_messages.fetch_add(1, Ordering::Relaxed) + 1;
    let mut body = empty_sync(n);
    body["rooms"] = json!({"join": {room_id(0): {
        "timeline": {"events": [message(0, 1000 + k, BOB, &format!("A new message, number {k}"))],
                     "limited": false, "prev_batch": format!("live{k}")},
        "unread_notifications": {"highlight_count": 0, "notification_count": 1},
    }}});
    (200, body)
}

/// The routes the real account answers itself; `None` falls through to the generic ones (login, versions, filters,
/// key upload, the 404 for anything unknown).
async fn real_route(real: &Arc<real::Real>, req: &Request, shared: &Arc<Shared>) -> Option<(u16, &'static str, Vec<u8>)> {
    let p = req.path.as_str();
    let get = req.method == "GET";
    let json = |status: u16, v: Value| Some((status, "application/json", v.to_string().into_bytes()));
    if get && p.contains("/media/") && (p.contains("/thumbnail/") || p.contains("/download/")) {
        let mut parts = p.rsplit('/');
        let id = parts.next()?;
        let thumb = match (req.q("width"), req.q("height")) {
            (Some(w), Some(h)) => Some((w.parse().ok()?, h.parse().ok()?)),
            _ => None,
        };
        return match real.media(id, thumb) {
            Some((ct, body)) => Some((200, ct, body.as_ref().clone())),
            None => json(404, json!({"errcode": "M_NOT_FOUND", "error": "no such media"})),
        };
    }
    if get && p.ends_with("/sync") {
        return real_sync(real, req, shared).await.map(|(s, v)| (s, "application/json", v.to_string().into_bytes()));
    }
    if req.method == "POST" && p.ends_with("/keys/query") {
        let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
        let users: Vec<String> = body["device_keys"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        return json(200, real.keys_query(&users));
    }
    if get && p.ends_with("/pushrules/") {
        return json(200, real.push_rules());
    }
    if get && p.contains("/rooms/") && p.ends_with("/messages") {
        let room = p.split("/rooms/").nth(1)?.split('/').next()?.replace("%21", "!").replace("%3A", ":").replace("%3a", ":");
        let limit = req.q("limit").and_then(|l| l.parse().ok()).unwrap_or(20);
        return json(200, real.messages(&room, req.q("from"), limit));
    }
    if get && (p.ends_with("/members") || p.ends_with("/joined_members")) {
        let room = p.split("/rooms/").nth(1)?.split('/').next()?.replace("%21", "!").replace("%3A", ":").replace("%3a", ":");
        let members = real.members(&room);
        if p.ends_with("/joined_members") {
            let joined: serde_json::Map<String, Value> = members
                .iter()
                .map(|m| (m["state_key"].as_str().unwrap_or_default().to_owned(), json!({"display_name": m["content"]["displayname"], "avatar_url": m["content"]["avatar_url"]})))
                .collect();
            return json(200, json!({"joined": joined}));
        }
        return json(200, json!({"chunk": members}));
    }
    if get && p.contains("/profile/") {
        return json(200, json!({"displayname": "Alice"}));
    }
    None
}

/// The first sync is the account; later ones are empty until the next live message (a rotation over the first
/// eight rooms), which the poll that is waiting returns with at once.
async fn real_sync(real: &Arc<real::Real>, req: &Request, shared: &Arc<Shared>) -> Option<(u16, Value)> {
    let cfg = &shared.cfg;
    let Some(since) = req.q("since") else {
        return Some((200, real.first_sync(20)));
    };
    let n = since.trim_start_matches('s').parse::<u64>().unwrap_or(1).saturating_add(1);
    let asked = Duration::from_millis(req.q("timeout").and_then(|t| t.parse().ok()).unwrap_or(30_000));
    let mut hold = asked.min(cfg.hold);
    let due = cfg.message_every.map(|every| {
        let k = shared.live_messages.load(Ordering::Relaxed) + 1;
        (every * k as u32).saturating_sub(shared.started.elapsed())
    });
    let deliver = due.is_some_and(|d| d <= hold);
    if let Some(d) = due.filter(|d| *d <= hold) {
        hold = d;
    }
    tokio::time::sleep(hold).await;
    shared.polls.fetch_add(1, Ordering::Relaxed);
    let mut body = empty_sync(n);
    if deliver {
        let k = shared.live_messages.fetch_add(1, Ordering::Relaxed) + 1;
        let r = (k as usize) % 8.min(real.rooms.len().max(1));
        body["rooms"] = json!({"join": {real::room_id(r): {
            "timeline": {"events": [real.live_event(r, k)], "limited": false, "prev_batch": format!("live{k}")},
            "unread_notifications": {"highlight_count": 0, "notification_count": 1},
        }}});
    }
    Some((200, body))
}
