//! A fixture Mumble server in its OWN process, for `--perf-probe` (`resource-check.sh`).
//!
//! `pa-mumble`'s tests have an in-process fake Murmur behind an in-memory pipe; the probe needs a
//! real socket (TCP and TLS, so the client's own dialer, trust gate and framing run) and a process
//! of its own, so that the server's memory and CPU are not counted as the client's.
//!
//! ```text
//! mock_murmur [--port N] [--speech-on SECS] [--speech-off SECS] [--log]
//! ```
//!
//! * `--port` listens there (default 0: any free port). The first line on stdout is
//!   `listening 127.0.0.1:<port>`; the script reads it.
//! * The server is self-signed (`rcgen`), as Murmur is by default: the client must be told to trust
//!   it (the probe does, as the dialog would).
//! * Channel tree: Root > Lobby, Games > Chess, Meeting. The client is session 7 in Lobby. Four
//!   other users: `alice` in Chess, `bob` and `carol` in Lobby, `dave` in Games.
//! * `bob` talks: `--speech-on` seconds of speech-like audio (a voiced tone with a syllable
//!   envelope, Opus at 40 kbit/s, 20 ms frames in the TCP tunnel), then `--speech-off` seconds of
//!   silence, for as long as a client is connected (defaults 4 and 8; `--speech-on 0` never
//!   speaks). A `Ping` is answered with a `Ping`, a `PermissionQuery` with every right.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::sync::Arc;
use std::time::Duration;

use pa_audio::opus::Encoder;
use pa_mumble::pb::Writer;
use pa_mumble::protocol::{self as p, FrameReader, msg};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;

const BOB: u32 = 9;

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn acceptor() -> TlsAcceptor {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut params = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).expect("params");
    params
        .subject_alt_names
        .push(rcgen::SanType::IpAddress("127.0.0.1".parse().expect("ip")));
    let key = rcgen::KeyPair::generate().expect("key");
    let cert = params.self_signed(&key).expect("cert");
    let signing = provider
        .key_provider
        .load_private_key(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            key.serialize_der(),
        )))
        .expect("signing key");
    let certified = Arc::new(rustls::sign::CertifiedKey::new(
        vec![CertificateDer::from(cert.der().to_vec())],
        signing,
    ));
    #[derive(Debug)]
    struct Fixed(Arc<rustls::sign::CertifiedKey>);
    impl rustls::server::ResolvesServerCert for Fixed {
        fn resolve(
            &self,
            _: rustls::server::ClientHello<'_>,
        ) -> Option<Arc<rustls::sign::CertifiedKey>> {
            Some(self.0.clone())
        }
    }
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Fixed(certified)));
    TlsAcceptor::from(Arc::new(config))
}

fn chan(id: u32, parent: u32, name: &str, position: u32) -> (u16, Vec<u8>) {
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

fn user(session: u32, name: &str, channel: u32) -> (u16, Vec<u8>) {
    (
        msg::USER_STATE,
        Writer::new()
            .uvarint(1, session.into())
            .string(3, name)
            .uvarint(5, channel.into())
            .finish(),
    )
}

/// A voice packet as the server sends it: header, speaker, sequence, length, opus.
fn voice(session: u32, seq: u32, opus: &[u8], terminator: bool) -> Vec<u8> {
    let mut out = vec![0x80];
    out.extend(pa_mumble::varint::encode(session.into()));
    out.extend(pa_mumble::varint::encode(seq.into()));
    out.extend(pa_mumble::varint::encode(
        opus.len() as u64 | if terminator { 0x2000 } else { 0 },
    ));
    out.extend_from_slice(opus);
    out
}

/// 20 ms of something that sounds like speech to an encoder: a 140 Hz voiced tone with harmonics,
/// under a 4 Hz syllable envelope.
fn speech_frame(frame: u64) -> Vec<f32> {
    (0..960)
        .map(|i| {
            let t = (frame * 960 + i) as f32 / 48_000.0;
            let env = 0.5 + 0.5 * (std::f32::consts::TAU * 4.0 * t).sin();
            let mut v = 0.0;
            for (h, a) in [(1.0, 1.0), (2.0, 0.6), (3.0, 0.4), (5.0, 0.2)] {
                v += a * (std::f32::consts::TAU * 140.0 * h * t).sin();
            }
            0.12 * env * v
        })
        .collect()
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let num = |n: &str, d: u64| arg(&args, n).and_then(|v| v.parse().ok()).unwrap_or(d);
    let (on, off) = (num("--speech-on", 4), num("--speech-off", 8));
    let log = args.iter().any(|a| a == "--log");
    let acceptor = acceptor();
    let listener = TcpListener::bind(("127.0.0.1", num("--port", 0) as u16))
        .await
        .expect("bind");
    println!("listening {}", listener.local_addr().expect("addr"));
    loop {
        let Ok((tcp, _)) = listener.accept().await else {
            continue;
        };
        let _ = tcp.set_nodelay(true);
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            match acceptor.accept(tcp).await {
                Ok(tls) => client(tls, on, off, log).await,
                Err(e) => eprintln!("tls: {e}"),
            }
        });
    }
}

async fn send(tls: &mut (impl AsyncWriteExt + Unpin), ty: u16, payload: &[u8]) -> bool {
    tls.write_all(&p::frame(ty, payload)).await.is_ok() && tls.flush().await.is_ok()
}

async fn client(tls: tokio_rustls::server::TlsStream<TcpStream>, on: u64, off: u64, log: bool) {
    let (mut rd, mut wr) = tokio::io::split(tls);
    let mut reader = FrameReader::new(1 << 24);
    let mut buf = [0u8; 8192];
    // The client speaks first (Version, Authenticate); the tree follows the Authenticate.
    let mut authed = false;
    while !authed {
        let Ok(n) = rd.read(&mut buf).await else {
            return;
        };
        if n == 0 {
            return;
        }
        let Ok(frames) = reader.push(&buf[..n]) else {
            return;
        };
        authed = frames.iter().any(|f| f.ty == msg::AUTHENTICATE);
    }
    let release = Writer::new()
        .uvarint(1, 0x0001_0500)
        .string(2, "1.5.0")
        .string(3, "Linux")
        .finish();
    let mut tree = vec![(msg::VERSION, release)];
    tree.extend([
        chan(0, 0, "Root", 0),
        chan(1, 0, "Lobby", 0),
        chan(2, 0, "Games", 3),
        chan(3, 2, "Chess", 1),
        chan(4, 0, "Meeting", 4),
        user(7, "me", 1),
        user(8, "alice", 3),
        user(BOB, "bob", 1),
        user(10, "carol", 1),
        user(11, "dave", 2),
        (
            msg::SERVER_SYNC,
            Writer::new()
                .uvarint(1, 7)
                .string(3, "Welcome to the fixture")
                .uvarint(4, 0x80f)
                .finish(),
        ),
    ]);
    for (ty, payload) in tree {
        if !send(&mut wr, ty, &payload).await {
            return;
        }
    }
    if log {
        eprintln!("client synced");
    }

    // Speech: `on` seconds of 20 ms frames, then `off` seconds of nothing.
    let mut enc = Encoder::new(40_000).expect("opus");
    let mut ticker = tokio::time::interval(Duration::from_millis(20));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (mut frame, mut seq, mut speaking) = (0u64, 0u32, false);
    let mut phase = tokio::time::Instant::now();
    let mut out = [0u8; 1500];
    loop {
        tokio::select! {
            r = rd.read(&mut buf) => {
                let Ok(n) = r else { return };
                if n == 0 { return }
                let Ok(frames) = reader.push(&buf[..n]) else { return };
                for f in frames {
                    let ok = match f.ty {
                        msg::PING => send(&mut wr, msg::PING, &f.payload).await,
                        msg::PERMISSION_QUERY => {
                            let ch = pa_mumble::pb::read(&f.payload).u32(1);
                            send(&mut wr, msg::PERMISSION_QUERY,
                                 &Writer::new().uvarint(1, ch.into()).uvarint(2, 0x80f).finish()).await
                        }
                        _ => true,
                    };
                    if !ok { return }
                }
            }
            _ = ticker.tick(), if on > 0 => {
                let since = phase.elapsed();
                if speaking && since >= Duration::from_secs(on) {
                    speaking = false;
                    phase = tokio::time::Instant::now();
                    seq += 2;
                    if !send(&mut wr, msg::UDP_TUNNEL, &voice(BOB, seq, &[], true)).await { return }
                } else if !speaking && since >= Duration::from_secs(off) {
                    speaking = true;
                    phase = tokio::time::Instant::now();
                }
                if speaking {
                    let Ok(n) = enc.encode(&speech_frame(frame), &mut out) else { continue };
                    frame += 1;
                    seq += 2;
                    if !send(&mut wr, msg::UDP_TUNNEL, &voice(BOB, seq, &out[..n], false)).await { return }
                }
            }
        }
    }
}
