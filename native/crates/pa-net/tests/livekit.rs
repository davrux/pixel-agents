//! D17: the two transports LiveKit's signalling runs on, over pa-net's trust and proxy rules.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use futures_util::SinkExt;
use livekit_net::{Header, HttpMethod, TransportError};
use pa_net::{Transports, tls};
use yawc::frame::{Frame as WsFrame, OpCode};

fn transports(
    handle: &tls::TrustHandle,
    seen: Option<Arc<Mutex<Vec<tls::TrustPrompt>>>>,
) -> Arc<Transports> {
    let cb: Option<pa_net::OnUntrusted> =
        seen.map(|s| Arc::new(move |p| s.lock().unwrap().push(p)) as pa_net::OnUntrusted);
    Arc::new(Transports::new(tls::tofu_client_config_for(handle), cb))
}

#[tokio::test]
async fn conference_http_requests_pass_status_headers_and_body_through() {
    let srv = FakeHttp::start(|r| match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/validate") => Resp {
            status: 200,
            headers: vec![("x-thing".into(), "1".into())],
            body: b"hello".to_vec(),
        },
        ("POST", "/twirp/livekit.RoomService/CreateRoom") => Resp {
            status: 200,
            headers: vec![],
            body: r.body.clone(),
        },
        _ => Resp::json(401, "{\"error\":\"nope\"}"),
    })
    .await;
    let t = transports(&tls::TrustHandle::default(), None).http_client();
    let base = format!("http://127.0.0.1:{}", srv.port);
    let r = t
        .request(
            HttpMethod::Get,
            format!("{base}/validate"),
            vec![Header {
                name: "authorization".into(),
                value: "Bearer lk".into(),
            }],
            None,
        )
        .await
        .unwrap();
    assert_eq!((r.status, r.body.as_slice()), (200, &b"hello"[..]));
    assert!(
        r.headers
            .iter()
            .any(|h| h.name == "x-thing" && h.value == "1")
    );
    assert_eq!(srv.requests()[0].header("authorization"), Some("Bearer lk"));
    let r = t
        .request(
            HttpMethod::Post,
            format!("{base}/twirp/livekit.RoomService/CreateRoom"),
            vec![],
            Some(vec![1, 2, 3]),
        )
        .await
        .unwrap();
    assert_eq!(r.body, [1, 2, 3]);
    // a non-2xx is a response, not an error
    let r = t
        .request(HttpMethod::Get, format!("{base}/other"), vec![], None)
        .await
        .unwrap();
    assert_eq!(r.status, 401);
    // an unreachable host is a connection error
    assert!(matches!(
        t.request(HttpMethod::Get, "http://127.0.0.1:1/x".into(), vec![], None)
            .await,
        Err(TransportError::Connection(_))
    ));
}

#[tokio::test]
async fn conference_https_asks_the_shell_when_the_certificate_is_new() {
    let cert = self_signed(&["localhost"]);
    let srv = FakeHttp::start_tls(|_| Resp::json(200, "{}"), server_config(&cert)).await;
    let handle = tls::TrustHandle::default();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let t = transports(&handle, Some(seen.clone())).http_client();
    let url = format!("https://localhost:{}/x", srv.port);
    assert!(matches!(
        t.request(HttpMethod::Get, url.clone(), vec![], None).await,
        Err(TransportError::Connection(_))
    ));
    let p = seen.lock().unwrap().pop().expect("the shell was told");
    assert_eq!(p.fingerprint, tls::fingerprint(cert.der.as_ref()));
    handle.accept(&p.host, &p.fingerprint);
    assert_eq!(
        t.request(HttpMethod::Get, url, vec![], None)
            .await
            .unwrap()
            .status,
        200
    );
}

fn echo() -> WsHandler {
    Arc::new(|mut ws: WsServerSocket, _| {
        Box::pin(async move {
            loop {
                match ws.next_frame().await {
                    Ok(f) if f.opcode() == OpCode::Binary => {
                        if f.payload().as_ref() == b"bye" {
                            let _ = ws.send(WsFrame::close(1000.into(), b"")).await;
                            return;
                        }
                        ws.send(WsFrame::binary(f.payload().clone())).await.unwrap();
                    }
                    Ok(f) if f.opcode() == OpCode::Close => return,
                    Ok(_) => {}
                    Err(_) => return,
                }
            }
        })
    })
}

#[tokio::test]
async fn conference_websocket_sends_receives_and_ends() {
    let srv = FakeWs::start(echo()).await;
    let t = transports(&tls::TrustHandle::default(), None).ws_client();
    let url = format!("ws://127.0.0.1:{}/rtc?access_token=abc", srv.port);
    let conn = t
        .connect(
            url,
            vec![Header {
                name: "x-custom".into(),
                value: "yes".into(),
            }],
            5000,
        )
        .await
        .unwrap()
        .connection;
    conn.send(vec![9, 8, 7]).await.unwrap();
    assert_eq!(conn.recv().await.unwrap(), Some(vec![9, 8, 7]));
    assert_eq!(srv.upgrades.lock().unwrap()[0], "/rtc?access_token=abc");
    assert!(
        srv.headers.lock().unwrap()[0]
            .iter()
            .any(|(k, v)| k == "x-custom" && v == "yes"),
        "headers reach the upgrade"
    );
    assert!(
        srv.extensions.lock().unwrap()[0].is_none(),
        "no compression is offered to LiveKit"
    );
    conn.send(b"bye".to_vec()).await.unwrap();
    assert_eq!(
        conn.recv().await.unwrap(),
        None,
        "the peer closed: Ok(None)"
    );
    conn.close().await;
    assert!(
        matches!(conn.send(vec![1]).await, Err(TransportError::Closed))
            || conn.recv().await.unwrap().is_none()
    );
}

#[tokio::test]
async fn conference_websocket_connect_is_bounded_and_trust_aware() {
    let hole = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = hole.local_addr().unwrap().port();
    let _keep = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = hole.accept().await {
            held.push(s);
        }
    });
    let t = transports(&tls::TrustHandle::default(), None).ws_client();
    let t0 = std::time::Instant::now();
    let r = t
        .connect(format!("ws://127.0.0.1:{port}/"), vec![], 400)
        .await;
    assert!(matches!(r, Err(TransportError::Timeout)));
    assert!(t0.elapsed() < Duration::from_secs(3));
    // wss with an unknown certificate: the shell is asked, and after an accept it connects
    let cert = self_signed(&["localhost"]);
    let srv = FakeWs::start_tls(echo(), server_config(&cert)).await;
    let handle = tls::TrustHandle::default();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let t = transports(&handle, Some(seen.clone())).ws_client();
    let url = format!("wss://localhost:{}/rtc", srv.port);
    assert!(matches!(
        t.connect(url.clone(), vec![], 5000).await,
        Err(TransportError::Connection(_))
    ));
    let p = seen.lock().unwrap().pop().expect("asked");
    handle.accept(&p.host, &p.fingerprint);
    let conn = t.connect(url, vec![], 5000).await.unwrap().connection;
    conn.send(vec![1]).await.unwrap();
    assert_eq!(conn.recv().await.unwrap(), Some(vec![1]));
}

#[tokio::test]
async fn conference_registration_installs_both_transports_process_wide() {
    assert!(!livekit_net::has_http_client() && !livekit_net::has_ws_client());
    pa_net::livekit_transports(tls::tofu_client_config(&tls::TrustStore::default()));
    assert!(livekit_net::has_http_client() && livekit_net::has_ws_client());
    // and what livekit resolves is ours: a plain GET through it works
    let srv = FakeHttp::start(|_| Resp::json(200, "{\"ok\":true}")).await;
    let r = livekit_net::self_test_http_get(format!("http://127.0.0.1:{}/h", srv.port))
        .await
        .unwrap();
    assert_eq!(r.status, 200);
}
