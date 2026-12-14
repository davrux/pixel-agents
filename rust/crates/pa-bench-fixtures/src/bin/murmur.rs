//! A fixture Mumble server for `scripts/rust-bench.sh`, in its OWN process so that its memory and
//! CPU are never counted as the client's. Adapted from `native/crates/pa-app/examples/mock_murmur.rs`
//! with the speech source taken out: in the bench's daily scenario nobody talks.
//!
//! ```text
//! bench-murmur [--port N]
//! ```
//!
//! * `--port` listens there (default 0: any free port). The first two lines on stdout are
//!   `listening 127.0.0.1:<port>` and `fingerprint sha256/<base64>`, the leaf certificate in the
//!   format of `trusted-certs.json`, which is how the bench makes the client trust it without a
//!   dialog. Murmur is self-signed by default, and so is this (`rcgen`).
//! * Channel tree: Root > Lobby, Games > Chess, Meeting. The client is session 7 in Lobby. Four
//!   other users sit in it, `alice` in Chess, `bob` and `carol` in Lobby, `dave` in Games, and
//!   they say nothing. A `Ping` is answered with a `Ping`, a `PermissionQuery` with every right.
#![allow(clippy::print_stdout, clippy::print_stderr, missing_docs)]

use std::sync::Arc;

use pa_mumble::pb::Writer;
use pa_mumble::protocol::{self as p, FrameReader, msg};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

/// The acceptor and the fingerprint of its leaf.
fn acceptor() -> (TlsAcceptor, String) {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut params = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).expect("params");
    params
        .subject_alt_names
        .push(rcgen::SanType::IpAddress("127.0.0.1".parse().expect("ip")));
    let key = rcgen::KeyPair::generate().expect("key");
    let cert = params.self_signed(&key).expect("cert");
    let fingerprint = pa_mumble::trust_store::fingerprint(cert.der());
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
    (TlsAcceptor::from(Arc::new(config)), fingerprint)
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

#[tokio::main(flavor = "multi_thread", worker_threads = 1)]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let port = arg(&args, "--port")
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(0);
    let (acceptor, fingerprint) = acceptor();
    let listener = TcpListener::bind(("127.0.0.1", port)).await.expect("bind");
    println!("listening {}", listener.local_addr().expect("addr"));
    println!("fingerprint {fingerprint}");
    loop {
        let Ok((tcp, _)) = listener.accept().await else {
            continue;
        };
        let _ = tcp.set_nodelay(true);
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            match acceptor.accept(tcp).await {
                Ok(tls) => client(tls).await,
                Err(e) => eprintln!("tls: {e}"),
            }
        });
    }
}

async fn send(tls: &mut (impl AsyncWriteExt + Unpin), ty: u16, payload: &[u8]) -> bool {
    tls.write_all(&p::frame(ty, payload)).await.is_ok() && tls.flush().await.is_ok()
}

async fn client(tls: tokio_rustls::server::TlsStream<TcpStream>) {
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
        user(9, "bob", 1),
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
    // Then only answers: nobody talks, nothing is pushed.
    loop {
        let Ok(n) = rd.read(&mut buf).await else {
            return;
        };
        if n == 0 {
            return;
        }
        let Ok(frames) = reader.push(&buf[..n]) else {
            return;
        };
        for f in frames {
            let ok = match f.ty {
                msg::PING => send(&mut wr, msg::PING, &f.payload).await,
                msg::PERMISSION_QUERY => {
                    let ch = pa_mumble::pb::read(&f.payload).u32(1);
                    send(
                        &mut wr,
                        msg::PERMISSION_QUERY,
                        &Writer::new().uvarint(1, ch.into()).uvarint(2, 0x80f).finish(),
                    )
                    .await
                }
                _ => true,
            };
            if !ok {
                return;
            }
        }
    }
}
