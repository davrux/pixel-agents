//! The real socket: TLS to an in-process fake Murmur (rustls with an rcgen certificate), the trust
//! on first use matrix, the SNI rule, the PKCS#12 identity, and the recorded scenario of the
//! TypeScript session replayed over it. A real Murmur is CI-only (none is installed here).

mod common;

use common::*;
use futures_util::future::BoxFuture;
use pa_mumble::dial::{Target, TlsDialer, client_config};
use pa_mumble::protocol::{self as p, FrameReader, msg};
use pa_mumble::session::{self, SessionEvent, SessionHandle, SessionOptions};
use pa_mumble::trust::{TrustDecider, TrustGate};
use pa_net::tls::{TrustHandle, TrustPrompt, TrustStore, fingerprint};
use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

struct Identity {
    der: Vec<u8>,
    pkcs8: Vec<u8>,
}

fn identity(cn: &str, org: &str) -> Identity {
    let mut params = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
    params
        .subject_alt_names
        .push(rcgen::SanType::IpAddress("127.0.0.1".parse().unwrap()));
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, cn);
    params
        .distinguished_name
        .push(rcgen::DnType::OrganizationName, org);
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = params.self_signed(&key).unwrap();
    Identity {
        der: cert.der().to_vec(),
        pkcs8: key.serialize_der(),
    }
}

/// Asks for a client certificate, accepts whatever comes, never insists.
#[derive(Debug)]
struct AnyClient(WebPkiSupportedAlgorithms);

impl ClientCertVerifier for AnyClient {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
    fn client_auth_mandatory(&self) -> bool {
        false
    }
}

/// A connection the fake server accepted.
struct Accepted {
    sni: Option<String>,
    client_cert: Option<Vec<u8>>,
    stream: TlsStream<TcpStream>,
}

impl Accepted {
    async fn frames(&mut self, until: usize, limit: Duration) -> Vec<(u16, Vec<u8>)> {
        let mut r = FrameReader::new(1 << 24);
        let mut out = Vec::new();
        let deadline = tokio::time::Instant::now() + limit;
        let mut buf = [0u8; 4096];
        while out.len() < until {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(left, self.stream.read(&mut buf)).await {
                Ok(Ok(n)) if n > 0 => out.extend(
                    r.push(&buf[..n])
                        .unwrap()
                        .into_iter()
                        .map(|f| (f.ty, f.payload)),
                ),
                _ => break,
            }
        }
        out
    }
    async fn send(&mut self, ty: u16, payload: &[u8]) {
        self.stream.write_all(&p::frame(ty, payload)).await.unwrap();
    }
}

struct Murmur {
    port: u16,
    leaf: Vec<u8>,
    accepted: UnboundedReceiver<Accepted>,
}

#[derive(Default)]
struct ServerOpts {
    ask_client_cert: bool,
    /// Present this certificate with the key of ANOTHER identity: the handshake signature is wrong.
    wrong_key: bool,
}

async fn murmur(opts: ServerOpts) -> Murmur {
    let id = identity("Murmur", "Example Org");
    let other = identity("Other", "Elsewhere");
    let key_der = if opts.wrong_key {
        other.pkcs8.clone()
    } else {
        id.pkcs8.clone()
    };
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der));
    let builder = rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap();
    let builder = if opts.ask_client_cert {
        builder.with_client_cert_verifier(Arc::new(AnyClient(
            provider().signature_verification_algorithms,
        )))
    } else {
        builder.with_no_client_auth()
    };
    let signing = provider().key_provider.load_private_key(key).unwrap();
    let certified = Arc::new(rustls::sign::CertifiedKey::new(
        vec![CertificateDer::from(id.der.clone())],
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
    let config = builder.with_cert_resolver(Arc::new(Fixed(certified)));
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = unbounded_channel();
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let acceptor = acceptor.clone();
            let tx = tx.clone();
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(tcp).await {
                    let (_, conn) = stream.get_ref();
                    let sni = conn.server_name().map(str::to_owned);
                    let client_cert = conn
                        .peer_certificates()
                        .and_then(|c| c.first())
                        .map(|c| c.as_ref().to_vec());
                    let _ = tx.send(Accepted {
                        sni,
                        client_cert,
                        stream,
                    });
                }
            });
        }
    });
    Murmur {
        port,
        leaf: id.der,
        accepted: rx,
    }
}

struct CountingDecider {
    answer: bool,
    prompts: Mutex<Vec<TrustPrompt>>,
    calls: AtomicUsize,
}

impl CountingDecider {
    fn new(answer: bool) -> Arc<Self> {
        Arc::new(Self {
            answer,
            prompts: Mutex::default(),
            calls: AtomicUsize::new(0),
        })
    }
}

impl TrustDecider for CountingDecider {
    fn decide(&self, prompt: TrustPrompt) -> BoxFuture<'static, bool> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.prompts.lock().unwrap().push(prompt);
        let a = self.answer;
        Box::pin(async move { a })
    }
}

fn opts(host: &str, port: u16, channel: Option<&str>) -> SessionOptions {
    SessionOptions {
        target: Target {
            host: host.into(),
            port,
            pfx: None,
            passphrase: None,
        },
        username: "player".into(),
        password: String::new(),
        tokens: vec![],
        channel: channel.map(str::to_owned),
        release: "pixel-agents".into(),
        os: "linux".into(),
        os_version: "44.0.0".into(),
    }
}

fn start(o: SessionOptions, gate: &TrustGate) -> (SessionHandle, UnboundedReceiver<SessionEvent>) {
    let verifier = gate.verifier(&o.target.host);
    session::spawn(
        &tokio::runtime::Handle::current(),
        o,
        Arc::new(TlsDialer),
        verifier,
    )
}

async fn events_until_close(rx: &mut UnboundedReceiver<SessionEvent>) -> Vec<SessionEvent> {
    let mut out = Vec::new();
    while let Ok(Some(e)) = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await {
        let done = e == SessionEvent::Close;
        out.push(e);
        if done {
            break;
        }
    }
    out
}

fn gate(decider: Arc<CountingDecider>) -> (TrustGate, TrustHandle) {
    let trust = TrustHandle::new(TrustStore::default(), None);
    (TrustGate::new(trust.clone(), decider), trust)
}

#[tokio::test]
async fn mumble_04_an_unknown_certificate_is_asked_about_once_and_remembered() {
    let mut m = murmur(ServerOpts::default()).await;
    let decider = CountingDecider::new(true);
    let (g, trust) = gate(decider.clone());
    let (h, mut ev) = start(opts("localhost", m.port, None), &g);
    let mut conn = m.accepted.recv().await.unwrap();
    let frames = conn.frames(2, Duration::from_secs(5)).await;
    assert_eq!(
        frames.len(),
        2,
        "version and authenticate follow an accepted certificate"
    );
    assert_eq!(
        (frames[0].0, frames[1].0),
        (msg::VERSION, msg::AUTHENTICATE)
    );
    let prompt = decider.prompts.lock().unwrap()[0].clone();
    assert_eq!(prompt.host, "localhost");
    assert_eq!(prompt.fingerprint, fingerprint(&m.leaf));
    assert_eq!(
        (prompt.subject.as_str(), prompt.issuer.as_str()),
        ("CN=Murmur, O=Example Org", "CN=Murmur, O=Example Org")
    );
    let (title, message, detail) = prompt.dialog_texts("voice server");
    assert_eq!(title, "Untrusted voice server certificate");
    assert_eq!(message, "Trust the certificate for localhost?");
    assert!(detail.starts_with(&format!(
        "localhost presented a certificate that is not trusted by the system.\n\nSubject: CN=Murmur, O=Example Org\nIssuer:  CN=Murmur, O=Example Org\nFingerprint: {}\n\nOnly trust this if you recognize the voice server.",
        fingerprint(&m.leaf)
    )));
    assert!(
        trust.is_trusted("localhost", &fingerprint(&m.leaf)),
        "an accept is remembered"
    );
    h.close();
    assert_eq!(events_until_close(&mut ev).await, vec![SessionEvent::Close]);

    // The next connection to the same host passes without a question.
    let (h2, _ev2) = start(opts("localhost", m.port, None), &g);
    let mut conn2 = m.accepted.recv().await.unwrap();
    assert_eq!(conn2.frames(2, Duration::from_secs(5)).await.len(), 2);
    assert_eq!(decider.calls.load(Ordering::SeqCst), 1);
    h2.close();
}

#[tokio::test]
async fn mumble_04_a_refused_certificate_sends_not_one_byte_and_is_certificate_rejected() {
    let mut m = murmur(ServerOpts::default()).await;
    let decider = CountingDecider::new(false);
    let (g, trust) = gate(decider.clone());
    let (_h, mut ev) = start(opts("127.0.0.1", m.port, None), &g);
    let mut conn = m.accepted.recv().await.unwrap();
    let evs = events_until_close(&mut ev).await;
    assert_eq!(
        evs,
        vec![
            SessionEvent::Error("certificate-rejected".into()),
            SessionEvent::Close
        ]
    );
    assert!(
        conn.frames(1, Duration::from_millis(300)).await.is_empty(),
        "no frame before trust"
    );
    assert!(!trust.is_trusted("127.0.0.1", &fingerprint(&m.leaf)));
}

#[tokio::test]
async fn mumble_04_a_changed_fingerprint_asks_again_and_the_old_one_stays_trusted() {
    let mut m = murmur(ServerOpts::default()).await;
    let decider = CountingDecider::new(true);
    let (g, trust) = gate(decider.clone());
    trust.accept("localhost", "sha256/an-older-certificate");
    let (h, _ev) = start(opts("localhost", m.port, None), &g);
    let mut conn = m.accepted.recv().await.unwrap();
    assert_eq!(conn.frames(2, Duration::from_secs(5)).await.len(), 2);
    assert_eq!(
        decider.calls.load(Ordering::SeqCst),
        1,
        "a certificate not in the list is asked about"
    );
    assert!(trust.is_trusted("localhost", "sha256/an-older-certificate"));
    assert!(trust.is_trusted("localhost", &fingerprint(&m.leaf)));
    h.close();
}

#[tokio::test]
async fn mumble_03_the_handshake_signature_is_verified_even_for_a_pinned_certificate() {
    let mut m = murmur(ServerOpts {
        wrong_key: true,
        ..Default::default()
    })
    .await;
    let decider = CountingDecider::new(true);
    let (g, trust) = gate(decider.clone());
    // Even a certificate the user already trusts proves nothing to someone without its key.
    trust.accept("127.0.0.1", &fingerprint(&m.leaf));
    let (_h, mut ev) = start(opts("127.0.0.1", m.port, None), &g);
    let evs = events_until_close(&mut ev).await;
    assert!(
        matches!(evs.first(), Some(SessionEvent::Error(e)) if e != "certificate-rejected"),
        "{evs:?}"
    );
    assert_eq!(decider.calls.load(Ordering::SeqCst), 0);
    drop(m.accepted.try_recv());
}

#[tokio::test]
async fn mumble_03_sni_is_sent_for_a_name_and_never_for_an_address() {
    let mut m = murmur(ServerOpts::default()).await;
    let decider = CountingDecider::new(true);
    let (g, _) = gate(decider);
    // `localhost` resolves to ::1 and 127.0.0.1; the server listens on the second only, so this
    // also proves a refused first address does not cost the connection.
    let (h, _ev) = start(opts("localhost", m.port, None), &g);
    let named = m.accepted.recv().await.unwrap();
    assert_eq!(named.sni.as_deref(), Some("localhost"));
    h.close();
    let (h, _ev) = start(opts("127.0.0.1", m.port, None), &g);
    let literal = m.accepted.recv().await.unwrap();
    assert_eq!(literal.sni, None, "an IP literal gets no SNI");
    h.close();
}

fn p12(id: &Identity, passphrase: &str, legacy: bool) -> Vec<u8> {
    use p12_keystore::{
        Certificate, EncryptionAlgorithm, KeyStore, KeyStoreEntry, MacAlgorithm, PrivateKey,
        PrivateKeyChain,
    };
    let mut ks = KeyStore::new();
    let chain = PrivateKeyChain::new(
        b"1".to_vec(),
        PrivateKey::from_der(&id.pkcs8).unwrap(),
        [Certificate::from_der(&id.der).unwrap()],
    );
    ks.add_entry("identity", KeyStoreEntry::PrivateKeyChain(chain));
    let w = ks.writer(passphrase);
    if legacy {
        // What the official Mumble client exports.
        w.encryption_algorithm(EncryptionAlgorithm::PbeWithShaAnd3KeyTripleDesCbc)
            .mac_algorithm(MacAlgorithm::HmacSha1)
            .write()
            .unwrap()
    } else {
        w.write().unwrap()
    }
}

#[tokio::test]
async fn mumble_03_a_pkcs12_identity_is_presented_and_a_wrong_passphrase_is_named() {
    let mut m = murmur(ServerOpts {
        ask_client_cert: true,
        ..Default::default()
    })
    .await;
    let mine = identity("Eve", "Me");
    let decider = CountingDecider::new(true);
    let (g, _) = gate(decider);
    for legacy in [false, true] {
        let mut o = opts("127.0.0.1", m.port, None);
        o.target.pfx = Some(p12(&mine, "s3cret", legacy));
        o.target.passphrase = Some("s3cret".into());
        let (h, _ev) = start(o, &g);
        let conn = m.accepted.recv().await.unwrap();
        assert_eq!(
            conn.client_cert.as_deref(),
            Some(mine.der.as_slice()),
            "legacy={legacy}"
        );
        h.close();
    }
    // As a guest: nothing is presented.
    let (h, _ev) = start(opts("127.0.0.1", m.port, None), &g);
    assert_eq!(m.accepted.recv().await.unwrap().client_cert, None);
    h.close();
    // The wrong passphrase: the error says so, and nobody connects.
    let mut o = opts("127.0.0.1", m.port, None);
    o.target.pfx = Some(p12(&mine, "s3cret", true));
    o.target.passphrase = Some("nope".into());
    let (_h, mut ev) = start(o, &g);
    assert_eq!(
        events_until_close(&mut ev).await,
        vec![
            SessionEvent::Error("wrong certificate passphrase".into()),
            SessionEvent::Close
        ]
    );
    assert!(m.accepted.try_recv().is_err());
    // And a file that is no PKCS#12 at all is an error with its own text, not a panic.
    assert!(client_config(Some(b"junk"), Some("x")).is_err());
}

#[tokio::test]
async fn mumble_11_a_refused_connection_says_so() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let (g, _) = gate(CountingDecider::new(true));
    let (_h, mut ev) = start(opts("127.0.0.1", port, None), &g);
    assert_eq!(
        events_until_close(&mut ev).await,
        vec![
            SessionEvent::Error("connection refused — check the address and port".into()),
            SessionEvent::Close
        ]
    );
}

#[tokio::test]
#[ignore = "needs a resolver: an unresolvable name fails fast only where DNS answers"]
async fn mumble_11_an_unknown_host_says_so() {
    let (g, _) = gate(CountingDecider::new(true));
    let (_h, mut ev) = start(opts("no-such-host.invalid", 64738, None), &g);
    assert_eq!(
        events_until_close(&mut ev).await,
        vec![
            SessionEvent::Error("server not found — check the address".into()),
            SessionEvent::Close
        ]
    );
}

#[tokio::test]
async fn mumble_14_a_clean_leave_is_a_close_only_and_a_dropped_server_is_not_an_error() {
    let mut m = murmur(ServerOpts::default()).await;
    let (g, _) = gate(CountingDecider::new(true));
    let (h, mut ev) = start(opts("127.0.0.1", m.port, None), &g);
    let mut conn = m.accepted.recv().await.unwrap();
    assert_eq!(conn.frames(2, Duration::from_secs(5)).await.len(), 2);
    h.close();
    assert_eq!(events_until_close(&mut ev).await, vec![SessionEvent::Close]);
    // The server sees the end of the stream (close_notify) well inside the one-second grace.
    let mut buf = [0u8; 16];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), conn.stream.read(&mut buf))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    assert!(
        !h.live()
            || tokio::time::timeout(Duration::from_secs(2), async {
                while h.live() {
                    tokio::time::sleep(Duration::from_millis(10)).await
                }
            })
            .await
            .is_ok()
    );

    // The server hangs up on a synced session: a close, not an error.
    let (_h2, mut ev2) = start(opts("127.0.0.1", m.port, None), &g);
    let mut conn2 = m.accepted.recv().await.unwrap();
    conn2.frames(2, Duration::from_secs(5)).await;
    let (t, payload) = sync(1, "", None);
    conn2.send(t, &payload).await;
    drop(conn2);
    let evs = events_until_close(&mut ev2).await;
    assert!(
        matches!(evs.first(), Some(SessionEvent::Sync(_))),
        "{evs:?}"
    );
    assert_eq!(evs.last(), Some(&SessionEvent::Close));
    assert!(
        !evs.iter().any(|e| matches!(e, SessionEvent::Error(_))),
        "{evs:?}"
    );
}

/// The scenario the TypeScript session was recorded in, replayed over a real TLS connection: what
/// the client sends is byte-equal to what the original sent, and every event is the same.
#[tokio::test]
async fn mumble_05_the_recorded_scenario_over_tls_is_byte_equal_to_the_typescript_session() {
    let f = fixture("session.json");
    let sc = f["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "full")
        .unwrap();
    let mut m = murmur(ServerOpts::default()).await;
    let (g, _) = gate(CountingDecider::new(true));
    let (h, mut ev) = start(opts("127.0.0.1", m.port, sc["channel"].as_str()), &g);
    let mut conn = m.accepted.recv().await.unwrap();
    // Version and Authenticate first.
    let mut want_frames: Vec<(u16, Vec<u8>)> = sc["clientFrames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["type"].as_u64().unwrap() as u16, unhex(&s(f, "hex"))))
        .collect();
    let mut got = conn.frames(2, Duration::from_secs(5)).await;
    for step in sc["steps"].as_array().unwrap() {
        if let Some(srv) = step.get("server") {
            for fr in srv.as_array().unwrap() {
                let ty = fr["type"].as_u64().unwrap() as u16;
                let h = s(fr, "hex");
                if h == "__oversize__" {
                    let mut b = ty.to_be_bytes().to_vec();
                    b.extend_from_slice(&(8u32 * 1024 * 1024 + 1).to_be_bytes());
                    conn.stream.write_all(&b).await.unwrap();
                } else {
                    conn.send(ty, &unhex(&h)).await;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        } else if let Some(call) = step.get("client") {
            let a = step["args"].as_array().unwrap();
            let id = |i: usize| a[i].as_u64().unwrap() as u32;
            match call.as_str().unwrap() {
                "setSelfState" => {
                    h.set_self_state(a[0].as_bool().unwrap(), a[1].as_bool().unwrap())
                }
                "queryPermissions" => h.query_permissions(id(0)),
                "setListening" => h.set_listening(id(0), a[1].as_bool().unwrap()),
                "joinChannel" => h.join_channel(id(0)),
                "selfRegister" => h.self_register(),
                "sendAudio" => h.send_audio(unhex(a[0].as_str().unwrap()), a[1].as_bool().unwrap()),
                "sendText" => h.send_text(a[0].as_str().unwrap().to_owned()),
                other => panic!("unknown call {other}"),
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        } else if let Some(ms) = step.get("settle").and_then(Value::as_u64) {
            tokio::time::sleep(Duration::from_millis(ms)).await;
        }
    }
    h.close();
    got.extend(conn.frames(usize::MAX, Duration::from_millis(500)).await);
    let events = events_until_close(&mut ev).await;
    assert_eq!(got.len(), want_frames.len(), "client frames\n got {got:?}");
    for (i, (g, w)) in got.iter().zip(want_frames.drain(..)).enumerate() {
        assert_eq!(*g, w, "client frame {i}");
    }
    let want_events = sc["events"].as_array().unwrap();
    let got_events: Vec<Value> = events
        .iter()
        .filter(|e| !matches!(e, SessionEvent::Rejected(_)))
        .map(event_json)
        .collect();
    assert_eq!(
        got_events.len(),
        want_events.len(),
        "events\n got {got_events:#?}"
    );
    for (i, (g, w)) in got_events.iter().zip(want_events).enumerate() {
        assert_eq!(g, w, "event {i}");
    }
}
