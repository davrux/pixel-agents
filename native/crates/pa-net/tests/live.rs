#![allow(clippy::print_stderr)]
//! Gate S6, headless against an isolated server (MOCK=8) on port 2720: sign in, TOTP, join `uponu`
//! with 60 s of patches, art and television routes, the three join failures, setPassword ending the
//! session with a kick, and a killed server starting the health poll.
//!
//! One test, because the server is one process and its phases depend on each other.

mod common;

use std::time::{Duration, Instant};

use common::*;
use pa_net::auth::{self, SignInResult};
use pa_net::routes::{self, account, admin, art, tv};
use pa_net::{
    CloseReason, Http, JoinFailure, JoinOptions, NetError, RoomSession, SessionConfig,
    SessionEvent, SessionHandle, SharedToken, tls,
};
use pa_wire::{ClientMsg, ServerMsg, Tile};
use serde_json::json;

type Events = pa_net::EventRx<SessionEvent>;

const PASSWORD: &str = "nativepass-12345";

fn http_with(token: &SharedToken) -> Http {
    Http::new(
        pa_net::Origin::parse(&LiveServer::origin()).unwrap(),
        tls::tofu_client_config(&tls::TrustStore::default()),
        std::sync::Arc::new(token.clone()),
    )
}

async fn token_of(http: &Http, r: Result<SignInResult, NetError>) -> String {
    let _ = http;
    match r.unwrap() {
        SignInResult::Token(t) => t,
        other => panic!("expected a token, got {other:?}"),
    }
}

async fn next(rx: &mut Events) -> SessionEvent {
    tokio::time::timeout(Duration::from_secs(30), rx.recv())
        .await
        .expect("an event")
        .expect("stream ended")
}

async fn until(rx: &mut Events, pred: impl Fn(&SessionEvent) -> bool) -> Vec<SessionEvent> {
    let mut seen = Vec::new();
    loop {
        let e = next(rx).await;
        let hit = pred(&e);
        seen.push(e);
        if hit {
            return seen;
        }
    }
}

async fn join(http: &Http, zone: &str, password: Option<&str>) -> (SessionHandle, Events) {
    RoomSession::connect_with(
        http,
        JoinOptions {
            zone: zone.into(),
            arrive: false,
            password: password.map(str::to_owned),
        },
        SessionConfig::default(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_server_session() {
    let mut server = LiveServer::start(true).await;
    let bearer = SharedToken::new();
    let http = http_with(&bearer);

    // ---- health and accounts ----------------------------------------------------------------------
    auth::health(&http).await.expect("/health answers");
    let admin_tok = token_of(
        &http,
        auth::register(&http, "NativeAdmin", PASSWORD, ADMIN_TOKEN).await,
    )
    .await;
    assert_eq!(admin_tok.len(), 43, "a 32-byte base64url session id");
    assert_eq!(
        auth::sign_in(&http, "  NATIVEADMIN ", "nope")
            .await
            .unwrap(),
        SignInResult::Refused("Invalid login id or password.".into())
    );
    assert_eq!(
        auth::register(&http, "newbie", "pw", "wrong-token")
            .await
            .unwrap(),
        SignInResult::Refused("Invalid admin token.".into())
    );
    assert_eq!(
        auth::register(&http, "newbie", "short", ADMIN_TOKEN)
            .await
            .unwrap(),
        SignInResult::Refused("A password (min 6 chars) is required to create a user.".into())
    );
    assert_eq!(
        auth::sign_in(&http, "", "x").await.unwrap(),
        SignInResult::Refused(auth::NO_LOGIN_ID.into())
    );
    bearer.set(Some(admin_tok.clone()));
    let st = account::totp_status(&http).await.unwrap();
    assert!(!st.enabled && st.has_password);

    // ---- the throttle (HTTP-08, owner decision: the server's text for 429) -----------------------------
    let _ = token_of(
        &http,
        auth::register(&http, "throttled", PASSWORD, ADMIN_TOKEN).await,
    )
    .await;
    let mut last = SignInResult::Refused(String::new());
    for _ in 0..12 {
        last = auth::sign_in(&http, "throttled", "wrong-password")
            .await
            .unwrap();
    }
    assert_eq!(last, SignInResult::RateLimited);

    // ---- TOTP: enrol, sign in with a code, a recovery code, spend a ticket, switch off --------------------------
    let setup = account::totp_setup(&http).await.expect("setup");
    assert!(setup.uri.starts_with("otpauth://totp/") && setup.qr_svg.contains("<svg"));
    let now = now_secs();
    let codes = account::totp_enable(&http, &totp_code(&setup.secret, now), PASSWORD)
        .await
        .expect("enable");
    assert_eq!(codes.len(), 10);
    assert!(account::totp_status(&http).await.unwrap().enabled);
    let ticket = match auth::sign_in(&http, "nativeadmin", PASSWORD).await.unwrap() {
        SignInResult::NeedsTotp { ticket } => ticket,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        auth::totp(&http, &ticket, "000000").await.unwrap(),
        SignInResult::TotpRejected {
            message: "That code is not right.".into(),
            restart: false
        }
    );
    // the enrolment used this step; the next one is still inside the server's drift
    let next_code = totp_code(&setup.secret, now + 30);
    let t = token_of(&http, auth::totp(&http, &ticket, &next_code).await).await;
    assert_eq!(t.len(), 43);
    // a recovery code, once
    let ticket = match auth::sign_in(&http, "nativeadmin", PASSWORD).await.unwrap() {
        SignInResult::NeedsTotp { ticket } => ticket,
        other => panic!("{other:?}"),
    };
    let _ = token_of(&http, auth::totp(&http, &ticket, &codes[0]).await).await;
    let ticket = match auth::sign_in(&http, "nativeadmin", PASSWORD).await.unwrap() {
        SignInResult::NeedsTotp { ticket } => ticket,
        other => panic!("{other:?}"),
    };
    match auth::totp(&http, &ticket, &codes[0]).await.unwrap() {
        SignInResult::TotpRejected { restart: false, .. } => {}
        other => panic!("a spent recovery code: {other:?}"),
    }
    // five wrong codes spend the ticket: the fifth tells the user to start over
    let mut last = None;
    for _ in 0..4 {
        last = Some(auth::totp(&http, &ticket, "111111").await.unwrap());
    }
    match last.unwrap() {
        SignInResult::TotpRejected { restart, .. } => {
            assert!(restart, "the ticket is spent after five tries")
        }
        other => panic!("{other:?}"),
    }
    // switch it off with a recovery code and the password, then a plain sign-in works again
    account::totp_disable(&http, &codes[1], PASSWORD)
        .await
        .expect("disable");
    let admin_tok = token_of(&http, auth::sign_in(&http, "nativeadmin", PASSWORD).await).await;
    bearer.set(Some(admin_tok.clone()));

    // ---- the GET gate: what a client sees without and with a bearer (HTTP-20) -----------------------------------
    let anon = http_with(&SharedToken::new());
    let r = anon.get("/assets/tiled/sets.json", None).await.unwrap();
    assert_eq!(
        (r.status, r.error_text().as_deref()),
        (401, Some("unauthorized")),
        "no Accept: text/html, so JSON, not the login page"
    );
    let r = http.get("/assets/tiled/sets.json", None).await.unwrap();
    assert_eq!(r.status, 200);
    assert!(r.json().unwrap()["sheets"].is_array());
    let r = anon.get("/health", None).await.unwrap();
    assert_eq!(
        (r.status, r.json().unwrap()["ok"].as_bool()),
        (200, Some(true))
    );

    // ---- the account routes the settings call ------------------------------------------------------------
    let sso = account::sso_status(&http).await.unwrap();
    assert!(!sso.enabled && !sso.linked);
    assert_eq!(
        auth::oidc_probe(&http).await,
        None,
        "no provider is configured"
    );
    match auth::oidc_pair_start(&http).await {
        Err(NetError::Status {
            status: 404,
            reason,
        }) => assert_eq!(reason, "no identity provider is configured"),
        other => panic!("{other:?}"),
    }
    let cfg = routes::mumble_config(&http).await.unwrap();
    assert!(routes::mumble_suggestion(&cfg).is_none() || cfg["host"].is_string());
    let _ = routes::timetracking_config(&http).await.unwrap();
    assert!(routes::arcade::catalog(&http).await.unwrap()["games"].is_array());

    // ---- art and television refusals, verbatim -----------------------------------------------------------------
    match art::save_avatar(&http, b"x".to_vec(), "{\"name\":\"x\"}").await {
        Err(NetError::Status {
            status: 400,
            reason,
        }) => assert_eq!(reason, "not a PNG"),
        other => panic!("{other:?}"),
    }
    match art::save_avatar(&http, b"x".to_vec(), "").await {
        Err(NetError::Status {
            status: 400,
            reason,
        }) => assert_eq!(reason, "missing sheet metadata"),
        other => panic!("{other:?}"),
    }
    match tv::clear(&http, "bogus").await {
        Err(NetError::Status {
            status: 403,
            reason,
        }) => assert_eq!(reason, "walk up to the television again"),
        other => panic!("{other:?}"),
    }
    let sheet =
        std::fs::read(fixtures_dir().join(
            "http/bodies/261755f09da67239fe5b7e98d0f8edecc1285d3e9a327a6e4d405c350a0726a5.req",
        ))
        .unwrap();
    let spec = "{\"frame\":{\"w\":16,\"h\":32},\"tracks\":[{\"name\":\"walk\",\"frames\":3,\"play\":\"pingpong\"},{\"name\":\"typing\",\"frames\":2,\"play\":\"loop\"},{\"name\":\"reading\",\"frames\":2,\"play\":\"loop\"}]}";
    let header = art::sheet_header("native avatar", Some(spec), None);
    assert_eq!(art::precheck_header(&header), Ok(()));
    assert_eq!(art::precheck_sheet(&sheet, (16, 32)), Ok(()));
    art::save_avatar(&http, sheet.clone(), &header)
        .await
        .expect("an own avatar saves");
    art::save_asset(&http, "character", "native-skin", sheet.clone(), &header)
        .await
        .expect("an admin saves a skin");
    let _ = admin::call(
        &http,
        "POST",
        "/admin/users",
        Some(&json!({"loginId":"plainuser","password":PASSWORD,"role":"user"})),
    )
    .await
    .expect("create a plain user");
    let plain_tok = token_of(&http, auth::sign_in(&http, "plainuser", PASSWORD).await).await;
    let plain = SharedToken::new();
    plain.set(Some(plain_tok.clone()));
    let plain_http = http_with(&plain);
    match art::save_asset(
        &plain_http,
        "character",
        "native-skin",
        sheet.clone(),
        &header,
    )
    .await
    {
        Err(NetError::Status {
            status: 403,
            reason,
        }) => assert_eq!(reason, "forbidden"),
        other => panic!("{other:?}"),
    }
    art::save_avatar(&plain_http, sheet.clone(), &header)
        .await
        .expect("anyone saves their own avatar");

    // ---- joining: the three failures, classified (WIRE-13) -----------------------------------------------------------
    let dead = SharedToken::new();
    dead.set(Some("not-a-session-token".into()));
    let (_h, mut rx) = join(&http_with(&dead), "uponu", None).await;
    assert_eq!(
        next(&mut rx).await,
        SessionEvent::JoinFailed(JoinFailure::Auth)
    );
    let none = SharedToken::new();
    let (_h, mut rx) = join(&http_with(&none), "uponu", None).await;
    assert_eq!(
        next(&mut rx).await,
        SessionEvent::JoinFailed(JoinFailure::Auth)
    );
    let zones = admin::call(&http, "GET", "/admin/zones", None)
        .await
        .unwrap();
    let ids: Vec<String> = zones["zones"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|z| z["id"].as_str().map(str::to_owned))
        .collect();
    let other_zones: Vec<&String> = ids.iter().filter(|i| i.as_str() != "uponu").collect();
    assert!(
        other_zones.len() >= 2,
        "the bundled maps seed more zones: {ids:?}"
    );
    let (private_zone, locked_zone) = (other_zones[0].clone(), other_zones[1].clone());
    admin::call(
        &http,
        "PUT",
        &format!("/admin/zone/{private_zone}/private"),
        Some(&json!({"private":true})),
    )
    .await
    .unwrap();
    admin::call(
        &http,
        "PUT",
        &format!("/admin/zone/{locked_zone}/password"),
        Some(&json!({"password":"zonesecret1"})),
    )
    .await
    .unwrap();
    let (_h, mut rx) = join(&plain_http, &private_zone, None).await;
    assert_eq!(
        next(&mut rx).await,
        SessionEvent::JoinFailed(JoinFailure::Forbidden)
    );
    let (_h, mut rx) = join(&plain_http, &locked_zone, None).await;
    assert_eq!(
        next(&mut rx).await,
        SessionEvent::JoinFailed(JoinFailure::ZoneLocked)
    );
    let (_h, mut rx) = join(&plain_http, &locked_zone, Some("wrong-password")).await;
    assert_eq!(
        next(&mut rx).await,
        SessionEvent::JoinFailed(JoinFailure::ZoneLocked)
    );
    let (h, mut rx) = join(&plain_http, &locked_zone, Some("zonesecret1")).await;
    until(&mut rx, |e| matches!(e, SessionEvent::Joined)).await;
    h.close();
    h.closed().await;

    // ---- the room: join uponu, 60 s of patches ---------------------------------------------------------------------------
    let (h, mut rx) = join(&http, "uponu", None).await;
    let t_join = Instant::now();
    until(&mut rx, |e| matches!(e, SessionEvent::Joined)).await;
    let mut state_events = 0usize;
    let mut identity = None;
    let mut layout = false;
    let mut ticket = None;
    let mut sent_move = false;
    let mut moved = false;
    let mut start_xy = None;
    let mut last_event = Instant::now();
    let mut max_gap = Duration::ZERO;
    while t_join.elapsed() < Duration::from_secs(60) {
        match tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
            Ok(Some(SessionEvent::State(e))) => {
                state_events += e.len();
                max_gap = max_gap.max(last_event.elapsed());
                last_event = Instant::now();
            }
            Ok(Some(SessionEvent::Message(m))) => match m {
                ServerMsg::ViewerIdentity(v) => identity = Some(v),
                ServerMsg::LayoutLoaded(_) => layout = true,
                ServerMsg::TvScreenReady { ticket: t, .. } => ticket = Some(t),
                _ => {}
            },
            Ok(Some(SessionEvent::DecodeReport(d))) => panic!("decode report: {d:?}"),
            Ok(Some(SessionEvent::Closed(c))) => panic!("session closed early: {c:?}"),
            Ok(Some(_)) | Err(_) => {}
            Ok(None) => panic!("stream ended"),
        }
        // once our avatar exists: walk to a far tile and watch our pawn move in the mirror
        if let Some(id) = &identity {
            let own = h
                .mirror()
                .with(|d| {
                    d.state()
                        .characters
                        .get(&id.player_id.to_string())
                        .map(|c| (c.x, c.y))
                })
                .flatten();
            if start_xy.is_none() {
                start_xy = own;
            }
            if let (Some(a), Some(b)) = (start_xy, own) {
                if !sent_move {
                    h.send(ClientMsg::PlayerMove(Tile { col: 40, row: 47 }));
                    h.send(ClientMsg::Chat {
                        text: "hello from the native client".into(),
                    });
                    sent_move = true;
                } else if (a.0 - b.0).abs() > 8.0 || (a.1 - b.1).abs() > 8.0 {
                    moved = true;
                }
            }
        }
    }
    assert!(h.mirror().with(|d| d.state().characters.len()).unwrap() >= 1);
    assert!(
        state_events > 50,
        "patches kept arriving for 60 s ({state_events} changes)"
    );
    assert!(layout, "layoutLoaded arrived");
    let me = identity.expect("viewerIdentity");
    assert_eq!(me.user_id, "nativeadmin");
    assert!(
        me.protocol_known && me.protocol == pa_shared::consts::PROTOCOL_VERSION,
        "{} vs ours",
        me.protocol
    );
    assert!(
        sent_move && moved,
        "our own pawn walked after playerMove (the mirror followed)"
    );
    eprintln!("60 s: {state_events} state changes, longest quiet gap {max_gap:?}");

    // ---- television: walk up, get the ticket, upload, fetch, spend, clear --------------------------------------------------
    h.send(ClientMsg::ActionApproach(Tile { col: 0, row: 16 }));
    let t0 = Instant::now();
    while ticket.is_none() && t0.elapsed() < Duration::from_secs(90) {
        if let Ok(Some(SessionEvent::Message(ServerMsg::TvScreenReady { ticket: t, .. }))) =
            tokio::time::timeout(Duration::from_millis(500), rx.recv()).await
        {
            ticket = Some(t);
        }
    }
    let ticket = ticket.expect("tvScreenReady arrived after walking up to the television");
    let png =
        std::fs::read(fixtures_dir().join(
            "http/bodies/acb41f69b8bd7a013f2b94f031bd202617541c51822f65159fd657e20f8c333d.req",
        ))
        .unwrap();
    assert_eq!(tv::precheck_upload(&png, 32, 24, 2), Ok(()));
    // a refused upload keeps the ticket
    match tv::upload(
        &http,
        &ticket,
        png.clone(),
        &tv::upload_header(&ticket, 32, 24, &[100]),
    )
    .await
    {
        Err(NetError::Status {
            status: 400,
            reason,
        }) => assert_eq!(reason, "64×24 is not 1 frames of 32×24"),
        other => panic!("{other:?}"),
    }
    tv::upload(
        &http,
        &ticket,
        png.clone(),
        &tv::upload_header(&ticket, 32, 24, &[100, 250]),
    )
    .await
    .expect("upload");
    match tv::upload(
        &http,
        &ticket,
        png.clone(),
        &tv::upload_header(&ticket, 32, 24, &[100, 250]),
    )
    .await
    {
        Err(NetError::Status {
            status: 403,
            reason,
        }) => assert_eq!(reason, "walk up to the television again"),
        other => panic!("the spent ticket: {other:?}"),
    }
    let mut src = None;
    for _ in 0..40 {
        src = h
            .mirror()
            .with(|d| d.state().tv_screens.get("0,16").map(|t| t.src.clone()))
            .flatten();
        if src.is_some() {
            break;
        }
        let _ = tokio::time::timeout(Duration::from_millis(250), rx.recv()).await;
    }
    let src = src.expect("the synced tvScreens entry");
    let fetched = tv::fetch_picture(&http, &src).await.unwrap();
    assert_eq!(&fetched[..8], b"\x89PNG\r\n\x1a\n");
    assert!(matches!(
        tv::fetch_picture(&anon, &src).await,
        Err(NetError::Unauthorized)
    ));
    let got = http.get(&src, None).await.unwrap();
    assert_eq!(got.status, 200);
    assert_eq!(got.content_type.as_deref(), Some("image/png"));
    assert_eq!(
        got.cache_control.as_deref(),
        Some("private, max-age=31536000, immutable")
    );
    assert_eq!(&got.body[..8], b"\x89PNG\r\n\x1a\n");
    // the television route answers a validator with the picture again (the recorded fixture says so too)
    assert_eq!(
        got.etag.as_deref().map(|e| e.len()),
        Some(26),
        "\"<24 hex>\""
    );
    assert_eq!(
        http.get(&src, got.etag.as_deref()).await.unwrap().status,
        200
    );
    assert_eq!(
        http.get(&format!("{}x", &src[..src.len() - 1]), None)
            .await
            .unwrap()
            .status,
        404,
        "another hash"
    );

    // ---- compression: the same join with deflate on and off, through a byte counter ----------------------------------
    for deflate in [true, false] {
        let (port, stats) = tap(LIVE_PORT).await;
        let tapped = Http::new(
            pa_net::Origin::parse(&format!("http://127.0.0.1:{port}")).unwrap(),
            tls::tofu_client_config(&tls::TrustStore::default()),
            std::sync::Arc::new(bearer.clone()),
        );
        let cfg = SessionConfig {
            deflate,
            ..SessionConfig::default()
        };
        let (th, mut trx) = RoomSession::connect_with(
            &tapped,
            JoinOptions {
                zone: "uponu".into(),
                ..Default::default()
            },
            cfg,
        );
        let evs = until(&mut trx, |e| {
            matches!(e, SessionEvent::Message(ServerMsg::LayoutLoaded(_)))
        })
        .await;
        assert!(evs.iter().any(|e| matches!(e, SessionEvent::Joined)));
        th.close();
        th.closed().await;
        let s = stats.lock().unwrap().clone();
        let upgrade_answer = s.first_response_head.to_lowercase();
        assert!(upgrade_answer.contains("101"), "{upgrade_answer}");
        assert_eq!(
            upgrade_answer.contains("permessage-deflate"),
            deflate,
            "negotiated only when offered: {upgrade_answer}"
        );
        eprintln!(
            "deflate {deflate}: {} bytes from the server up to layoutLoaded",
            s.server_bytes
        );
        if deflate {
            DEFLATED.store(s.server_bytes, std::sync::atomic::Ordering::SeqCst);
        } else {
            let d = DEFLATED.load(std::sync::atomic::Ordering::SeqCst);
            assert!(
                d * 2 < s.server_bytes,
                "layoutLoaded arrives compressed: {d} vs {}",
                s.server_bytes
            );
        }
    }

    // ---- setPassword ends the session with 4100 -------------------------------------------------------------------------
    let _ = token_of(
        &http,
        auth::register(&http, "kickme", PASSWORD, ADMIN_TOKEN).await,
    )
    .await;
    let kick_tok = token_of(&http, auth::sign_in(&http, "kickme", PASSWORD).await).await;
    let k = SharedToken::new();
    k.set(Some(kick_tok));
    let khttp = http_with(&k);
    let (kh, mut krx) = join(&khttp, "uponu", None).await;
    until(&mut krx, |e| matches!(e, SessionEvent::Joined)).await;
    kh.send(ClientMsg::SetPassword("a-brand-new-password-1".into()));
    let evs = until(&mut krx, |e| matches!(e, SessionEvent::Closed(_))).await;
    assert_eq!(evs.last(), Some(&SessionEvent::Closed(CloseReason::Kicked)));
    assert!(krx.recv().await.is_none(), "kicked: no reconnect, no poll");
    // the token died with it: the next join is an auth failure (HTTP-37)
    let (_h, mut rx2) = join(&khttp, "uponu", None).await;
    assert_eq!(
        next(&mut rx2).await,
        SessionEvent::JoinFailed(JoinFailure::Auth)
    );
    assert!(matches!(
        auth::sign_in(&http, "kickme", PASSWORD).await.unwrap(),
        SignInResult::Refused(_)
    ));
    let _ = token_of(
        &http,
        auth::sign_in(&http, "kickme", "a-brand-new-password-1").await,
    )
    .await;

    // ---- the killed server: the poll starts, and restarting it brings the session back ----------------------------------
    server.kill();
    let t_kill = Instant::now();
    let evs = until(&mut rx, |e| matches!(e, SessionEvent::Closed(_))).await;
    assert_eq!(
        evs.last(),
        Some(&SessionEvent::Closed(CloseReason::ServerGone))
    );
    assert!(
        evs.contains(&SessionEvent::Reconnecting),
        "one attempt with the reconnection token first"
    );
    let t_gone = Instant::now();
    tokio::time::sleep(Duration::from_millis(3000)).await;
    server.restart().await;
    let t_up = Instant::now();
    let _ = until(&mut rx, |e| matches!(e, SessionEvent::ServerBack)).await;
    let back = Instant::now();
    assert!(
        back.duration_since(t_gone) >= Duration::from_millis(1500),
        "the first probe waits 1.5 s"
    );
    assert!(
        back.duration_since(t_up) <= Duration::from_millis(2600),
        "the poll found the restarted server within its 2 s period"
    );
    eprintln!(
        "killed at +0, session gone at +{:?}, server back at +{:?}, ServerBack at +{:?}",
        t_gone.duration_since(t_kill),
        t_up.duration_since(t_kill),
        back.duration_since(t_kill)
    );
    // and the same token still opens a room (sessions live in the database)
    let (h2, mut rx3) = join(&http, "uponu", None).await;
    until(&mut rx3, |e| matches!(e, SessionEvent::Joined)).await;
    h2.close();
    h2.closed().await;
}

static DEFLATED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[derive(Default, Clone)]
struct TapStats {
    first_response_head: String,
    server_bytes: usize,
}

/// A TCP forwarder to `to`: counts the bytes the server sends and keeps the first response's head
/// of the WebSocket upgrade (the connection that answers 101).
async fn tap(to: u16) -> (u16, std::sync::Arc<std::sync::Mutex<TapStats>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let stats = std::sync::Arc::new(std::sync::Mutex::new(TapStats::default()));
    let s2 = stats.clone();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = l.accept().await {
            let s3 = s2.clone();
            tokio::spawn(async move {
                let Ok(mut up) = tokio::net::TcpStream::connect(("127.0.0.1", to)).await else {
                    return;
                };
                let (mut cr, mut cw) = c.split();
                let (mut ur, mut uw) = up.split();
                let a = tokio::io::copy(&mut cr, &mut uw);
                let b = async {
                    let mut buf = vec![0u8; 16384];
                    let mut first = true;
                    let mut is_ws = false;
                    let mut head = Vec::new();
                    loop {
                        let n = ur.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        if first {
                            first = false;
                            let text = String::from_utf8_lossy(&buf[..n.min(600)]).to_string();
                            if text.starts_with("HTTP/1.1 101") {
                                is_ws = true;
                            }
                            head.extend_from_slice(&buf[..n]);
                            if is_ws {
                                let end = head
                                    .windows(4)
                                    .position(|w| w == b"\r\n\r\n")
                                    .map_or(head.len(), |p| p + 4);
                                s3.lock().unwrap().first_response_head =
                                    String::from_utf8_lossy(&head[..end]).into_owned();
                            }
                        }
                        if is_ws {
                            s3.lock().unwrap().server_bytes += n;
                        }
                        if cw.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                };
                let _ = tokio::join!(a, b);
            });
        }
    });
    (port, stats)
}
