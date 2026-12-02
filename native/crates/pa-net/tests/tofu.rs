//! Gate S6, the TOFU matrix: a TLS handshake through the verifier against a local rustls server
//! with rcgen certificates (http.md 3.16). Every case runs through `Http` (reqwest) and, where
//! the difference matters, through the tokio-rustls connector the WebSocket and Mumble use.

mod common;

use std::sync::Arc;

use common::*;
use pa_net::{NetError, tls};

fn ok_health(_: &Req) -> Resp {
    Resp::json(200, "{\"ok\":true}")
}

async fn probe(
    origin: &str,
    handle: &tls::TrustHandle,
    roots: &[rustls::pki_types::CertificateDer<'static>],
) -> Result<u16, NetError> {
    let http = pa_net::Http::new(
        pa_net::Origin::parse(origin).unwrap(),
        tls::tofu_client_config_with_roots(handle, roots.to_vec()),
        Arc::new(pa_net::FixedToken(None)),
    );
    http.get("/health", None).await.map(|r| r.status)
}

fn prompt_of(r: Result<u16, NetError>) -> tls::TrustPrompt {
    match r {
        Err(NetError::Trust(p)) => p,
        other => panic!("expected a trust prompt, got {other:?}"),
    }
}

#[tokio::test]
async fn http_30_valid_chain_from_a_trusted_root_needs_no_decision() {
    let ca = ca();
    let leaf = leaf(&ca, &["localhost"], "localhost", false);
    let srv = FakeHttp::start_tls(ok_health, server_config(&leaf)).await;
    let handle = tls::TrustHandle::default();
    let r = probe(
        &format!("https://localhost:{}", srv.port),
        &handle,
        std::slice::from_ref(&ca.der),
    )
    .await;
    assert_eq!(r.unwrap(), 200);
    assert!(handle.snapshot().hosts.is_empty(), "nothing was remembered");
}

#[tokio::test]
async fn http_30_unknown_self_signed_asks_and_a_stored_fingerprint_accepts() {
    let cert = self_signed(&["localhost"]);
    let srv = FakeHttp::start_tls(ok_health, server_config(&cert)).await;
    let origin = format!("https://localhost:{}", srv.port);
    let handle = tls::TrustHandle::default();
    let p = prompt_of(probe(&origin, &handle, &[]).await);
    assert_eq!(p.host, "localhost");
    assert_eq!(p.fingerprint, tls::fingerprint(cert.der.as_ref()));
    assert!(p.fingerprint.starts_with("sha256/") && p.fingerprint.ends_with('='));
    assert_eq!(p.subject, "rcgen self signed cert");
    assert_eq!(p.issuer, "rcgen self signed cert");
    assert!(!p.reason.is_empty());
    // declined (nothing stored): the next request asks again
    prompt_of(probe(&origin, &handle, &[]).await);
    // accepted: the same handle's NEXT handshake goes through, no new client needed
    handle.accept(&p.host, &p.fingerprint);
    assert_eq!(probe(&origin, &handle, &[]).await.unwrap(), 200);
}

#[tokio::test]
async fn http_30_trust_is_per_host_and_ignores_the_port() {
    let cert = self_signed(&["localhost"]);
    let a = FakeHttp::start_tls(ok_health, server_config(&cert)).await;
    let b = FakeHttp::start_tls(ok_health, server_config(&cert)).await;
    let handle = tls::TrustHandle::default();
    let p = prompt_of(probe(&format!("https://localhost:{}", a.port), &handle, &[]).await);
    handle.accept(&p.host, &p.fingerprint);
    assert_eq!(
        probe(&format!("https://localhost:{}", b.port), &handle, &[])
            .await
            .unwrap(),
        200
    );
    // another host name does not inherit it (the IP is a different key)
    let ip = self_signed(&["127.0.0.1"]);
    let c = FakeHttp::start_tls(ok_health, server_config(&ip)).await;
    let p2 = prompt_of(probe(&format!("https://127.0.0.1:{}", c.port), &handle, &[]).await);
    assert_eq!(p2.host, "127.0.0.1");
}

#[tokio::test]
async fn http_30_expired_and_wrong_name_are_tofu_decisions_and_a_stored_match_skips_the_checks() {
    let ca = ca();
    let expired = leaf(&ca, &["localhost"], "old.example", true);
    let srv = FakeHttp::start_tls(ok_health, server_config(&expired)).await;
    let origin = format!("https://localhost:{}", srv.port);
    let handle = tls::TrustHandle::default();
    let p = prompt_of(probe(&origin, &handle, std::slice::from_ref(&ca.der)).await);
    assert!(
        p.reason.to_lowercase().contains("expired"),
        "reason: {}",
        p.reason
    );
    assert_eq!(p.subject, "old.example");
    assert_eq!(p.issuer, "Test Root");
    handle.accept(&p.host, &p.fingerprint);
    assert_eq!(
        probe(&origin, &handle, std::slice::from_ref(&ca.der))
            .await
            .unwrap(),
        200,
        "accepted after expiry too"
    );

    let other = leaf(&ca, &["other.example"], "other.example", false);
    let srv = FakeHttp::start_tls(ok_health, server_config(&other)).await;
    let origin = format!("https://localhost:{}", srv.port);
    let handle = tls::TrustHandle::default();
    let p = prompt_of(probe(&origin, &handle, std::slice::from_ref(&ca.der)).await);
    assert!(
        p.reason.to_lowercase().contains("name")
            || p.reason.to_lowercase().contains("not valid for"),
        "reason: {}",
        p.reason
    );
    handle.accept(&p.host, &p.fingerprint);
    assert_eq!(
        probe(&origin, &handle, std::slice::from_ref(&ca.der))
            .await
            .unwrap(),
        200
    );
}

#[tokio::test]
async fn http_30_a_changed_certificate_asks_again_and_the_old_one_stays_trusted() {
    let first = self_signed(&["localhost"]);
    let second = self_signed(&["localhost"]);
    let handle = tls::TrustHandle::default();
    let a = FakeHttp::start_tls(ok_health, server_config(&first)).await;
    let p1 = prompt_of(probe(&format!("https://localhost:{}", a.port), &handle, &[]).await);
    handle.accept(&p1.host, &p1.fingerprint);
    let b = FakeHttp::start_tls(ok_health, server_config(&second)).await;
    let ob = format!("https://localhost:{}", b.port);
    let p2 = prompt_of(probe(&ob, &handle, &[]).await);
    assert_ne!(p1.fingerprint, p2.fingerprint);
    handle.accept(&p2.host, &p2.fingerprint);
    assert_eq!(handle.snapshot().hosts["localhost"].len(), 2);
    assert_eq!(
        probe(&format!("https://localhost:{}", a.port), &handle, &[])
            .await
            .unwrap(),
        200
    );
}

#[tokio::test]
async fn http_30_a_trusted_fingerprint_without_the_key_fails_the_handshake() {
    let honest = self_signed(&["localhost"]);
    let thief = self_signed(&["localhost"]);
    // the thief presents the honest certificate (public) but can only sign with its own key
    let srv = FakeHttp::start_tls(ok_health, server_config_wrong_key(&honest, &thief)).await;
    let handle = tls::TrustHandle::default();
    handle.accept("localhost", &tls::fingerprint(honest.der.as_ref()));
    let r = probe(&format!("https://localhost:{}", srv.port), &handle, &[]).await;
    match r {
        Err(NetError::Transport(m)) => {
            assert!(m.contains("BadSignature"), "{m}");
        }
        other => panic!("the handshake must fail on the signature, got {other:?}"),
    }
}

#[tokio::test]
async fn http_30_the_tokio_rustls_connector_sees_the_same_decision() {
    // what the WebSocket and Mumble use: a bare TlsConnector over the same config
    let cert = self_signed(&["localhost"]);
    let srv = FakeHttp::start_tls(ok_health, server_config(&cert)).await;
    let handle = tls::TrustHandle::default();
    let connect = |handle: &tls::TrustHandle| {
        let cfg = tls::tofu_client_config_for(handle);
        let port = srv.port;
        async move {
            let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
            tokio_rustls::TlsConnector::from(cfg)
                .connect(name, tcp)
                .await
                .map(|_| ())
        }
    };
    let err = connect(&handle).await.unwrap_err();
    let p = tls::trust_prompt_in(&err).expect("the prompt travels in the io::Error");
    assert_eq!(p.fingerprint, tls::fingerprint(cert.der.as_ref()));
    handle.accept(&p.host, &p.fingerprint);
    connect(&handle).await.unwrap();
}

#[tokio::test]
async fn http_31_a_snapshot_config_honours_a_stored_file() {
    let cert = self_signed(&["localhost"]);
    let srv = FakeHttp::start_tls(ok_health, server_config(&cert)).await;
    // the file as Electron wrote it: compact JSON.stringify of host -> [fingerprints]
    let text = format!(
        "{{\"localhost\":[\"{}\"]}}",
        tls::fingerprint(cert.der.as_ref())
    );
    let store = tls::TrustStore::parse(&text);
    let http = pa_net::Http::new(
        pa_net::Origin::parse(&format!("https://localhost:{}", srv.port)).unwrap(),
        tls::tofu_client_config(&store),
        Arc::new(pa_net::FixedToken(None)),
    );
    assert_eq!(http.get("/health", None).await.unwrap().status, 200);
}
