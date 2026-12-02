//! HTTP-05 .. HTTP-11, HTTP-13, HTTP-24, HTTP-25, HTTP-27 .. HTTP-29, EDITORS-54, EDITORS-55,
//! EDITORS-65, EDITORS-66, SCENE-71: the route clients against a fake server, with the requests
//! compared to the ones recorded from the Electron client's own code paths.

mod common;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use common::*;
use pa_net::auth::{self, PollEnd, PollStep, SignInResult};
use pa_net::routes::{self, account, admin, art, tv};
use pa_net::{NetError, SharedToken};
use serde_json::{Value, json};

fn rt_json(req: &Req) -> Value {
    serde_json::from_slice(&req.body).unwrap()
}

// ---- sign-in -------------------------------------------------------------------------------------------

#[tokio::test]
async fn http_06_sign_in_request_shape_and_the_interpretation_table() {
    let srv = FakeHttp::start(|r| match r.path.as_str() {
        "/desktop/token" => {
            let b: Value = serde_json::from_slice(&r.body).unwrap();
            match b["username"].as_str().unwrap() {
                "ok" => Resp::json(200, "{\"token\":\"TOK\"}"),
                "notoken" => Resp::json(200, "{}"),
                "emptytoken" => Resp::json(200, "{\"token\":\"\"}"),
                "wrong" => Resp::json(401, "{\"error\":\"Invalid login id or password.\"}"),
                "totp" => Resp::json(
                    401,
                    "{\"error\":\"x\",\"totpRequired\":true,\"ticket\":\"T1\"}",
                ),
                "totpnoticket" => Resp::json(
                    401,
                    "{\"error\":\"two-factor\",\"totpRequired\":true,\"ticket\":\"\"}",
                ),
                "plain401" => Resp::json(401, "not json"),
                "disabled" => Resp::json(403, "{\"error\":\"This account has been disabled.\"}"),
                "throttled" => Resp::json(
                    429,
                    "{\"error\":\"Too many attempts — wait a minute and try again.\"}",
                ),
                _ => Resp::json(500, "{\"error\":\"boom\"}"),
            }
        }
        _ => Resp::empty(404),
    })
    .await;
    let http = http_for(&srv.origin(), Some("SHOULD-NOT-BE-SENT-FOR-SIGNIN?"));
    let go = |u: &'static str| {
        let http = http.clone();
        async move { auth::sign_in(&http, u, "pw secret ").await.unwrap() }
    };
    assert_eq!(go("ok").await, SignInResult::Token("TOK".into()));
    assert_eq!(
        go("notoken").await,
        SignInResult::Refused(auth::GENERIC_ERROR.into())
    );
    assert_eq!(
        go("emptytoken").await,
        SignInResult::Refused(auth::GENERIC_ERROR.into())
    );
    assert_eq!(
        go("wrong").await,
        SignInResult::Refused("Invalid login id or password.".into())
    );
    assert_eq!(
        go("totp").await,
        SignInResult::NeedsTotp {
            ticket: "T1".into()
        }
    );
    assert_eq!(
        go("totpnoticket").await,
        SignInResult::Refused("two-factor".into())
    );
    assert_eq!(
        go("plain401").await,
        SignInResult::Refused(auth::GENERIC_ERROR.into())
    );
    assert_eq!(
        go("disabled").await,
        SignInResult::Refused("This account has been disabled.".into())
    );
    assert_eq!(go("throttled").await, SignInResult::RateLimited);
    assert_eq!(
        go("other").await,
        SignInResult::Refused(auth::GENERIC_ERROR.into())
    );
    // a transport failure is an error, not a refusal
    let dead = http_for("http://127.0.0.1:1", None);
    assert!(matches!(
        auth::sign_in(&dead, "ok", "x").await,
        Err(NetError::Transport(_))
    ));

    // request shape: the normalised id, the password untouched, JSON, key order username, password
    let first = &srv.requests()[0];
    assert_eq!(first.method, "POST");
    assert_eq!(first.header("content-type"), Some("application/json"));
    assert_eq!(
        String::from_utf8_lossy(&first.body),
        "{\"username\":\"ok\",\"password\":\"pw secret \"}"
    );
}

#[tokio::test]
async fn http_07_registration_and_the_local_refusals() {
    let srv = FakeHttp::start(|_| Resp::json(200, "{\"token\":\"T\"}")).await;
    let http = http_for(&srv.origin(), None);
    // an empty (after trim) admin token never leaves the machine
    assert_eq!(
        auth::register(&http, "Eric", "pw", " \u{00A0} ")
            .await
            .unwrap(),
        SignInResult::Refused(auth::NO_ADMIN_TOKEN.into())
    );
    assert_eq!(
        auth::sign_in(&http, "  \u{00A0}", "pw").await.unwrap(),
        SignInResult::Refused(auth::NO_LOGIN_ID.into())
    );
    assert!(srv.requests().is_empty());
    assert_eq!(
        auth::register(&http, "  Eric ", "pw", " nativetest12 ")
            .await
            .unwrap(),
        SignInResult::Token("T".into())
    );
    let r = &srv.requests()[0];
    assert_eq!(
        String::from_utf8_lossy(&r.body),
        "{\"username\":\"eric\",\"password\":\"pw\",\"token\":\"nativetest12\"}"
    );
}

#[tokio::test]
async fn http_09_totp_second_step_and_the_restart_rule() {
    let srv = FakeHttp::start(|r| {
        let b: Value = serde_json::from_slice(&r.body).unwrap();
        match b["code"].as_str().unwrap() {
            "123456" => Resp::json(200, "{\"token\":\"TOK\"}"),
            "wrong" => Resp::json(401, "{\"error\":\"That code is not right.\",\"ticketAlive\":true}"),
            "gone" => Resp::json(401, "{\"error\":\"That sign-in expired — enter your password again.\",\"ticketAlive\":false}"),
            "disabled" => Resp::json(403, "{\"error\":\"This account has been disabled.\"}"),
            "nobody" => Resp::json(200, "{}"),
            "garbage" => Resp::json(500, "<html>"),
            _ => Resp::empty(500),
        }
    })
    .await;
    let http = http_for(&srv.origin(), None);
    let t = |c: &'static str| {
        let http = http.clone();
        async move { auth::totp(&http, "T1", c).await.unwrap() }
    };
    assert_eq!(t("123456").await, SignInResult::Token("TOK".into()));
    let rej = |m: &str, restart: bool| SignInResult::TotpRejected {
        message: m.into(),
        restart,
    };
    assert_eq!(t("wrong").await, rej("That code is not right.", false));
    assert_eq!(
        t("gone").await,
        rej("That sign-in expired — enter your password again.", true)
    );
    assert_eq!(
        t("disabled").await,
        rej("This account has been disabled.", true),
        "no ticketAlive: restart"
    );
    assert_eq!(
        t("nobody").await,
        rej(auth::GENERIC_ERROR, true),
        "a 2xx without a token restarts"
    );
    assert_eq!(t("garbage").await, rej(auth::GENERIC_ERROR, true));
    // the code goes unmodified (spaces, dashes, case)
    let _ = auth::totp(&http, "T1", " 12-34 56 ").await;
    let last = srv.requests().last().unwrap().clone();
    assert_eq!(
        String::from_utf8_lossy(&last.body),
        "{\"ticket\":\"T1\",\"code\":\" 12-34 56 \"}"
    );
}

// ---- the provider -------------------------------------------------------------------------------------

#[tokio::test]
async fn http_10_provider_probe() {
    for (status, body, want) in [
        (
            200,
            "{\"enabled\":true,\"label\":\"Zitadel\"}",
            Some("Zitadel"),
        ),
        (
            200,
            "{\"enabled\":true,\"label\":\"\"}",
            Some(auth::DEFAULT_PROVIDER_LABEL),
        ),
        (
            200,
            "{\"enabled\":true}",
            Some(auth::DEFAULT_PROVIDER_LABEL),
        ),
        (200, "{\"enabled\":false,\"label\":\"Zitadel\"}", None),
        (200, "{\"enabled\":\"true\"}", None),
        (200, "nope", None),
        (500, "{\"enabled\":true}", None),
    ] {
        assert_eq!(
            auth::interpret_probe(status, body.as_bytes()).as_deref(),
            want,
            "{status} {body}"
        );
    }
    let srv = FakeHttp::start(|r| {
        assert_eq!(r.path, "/auth/oauth/config");
        assert!(r.header("authorization").is_none(), "public: no bearer");
        Resp::json(200, "{\"enabled\":true,\"label\":\"Acme\"}")
    })
    .await;
    assert_eq!(
        auth::oidc_probe(&http_for(&srv.origin(), Some("T")))
            .await
            .as_deref(),
        Some("Acme")
    );
    assert_eq!(
        auth::oidc_probe(&http_for("http://127.0.0.1:1", None)).await,
        None
    );
}

#[tokio::test]
async fn http_11_pairing_start_interpretation_and_poll_steps() {
    let ok = br#"{"authUrl":"https://idp/x","deviceCode":"DC","intervalSeconds":0.2,"expiresInSeconds":30,"label":"Z"}"#;
    let s = auth::interpret_pairing_start(200, ok, auth::PROVIDER_START_ERROR).unwrap();
    assert_eq!(
        (s.auth_url.as_str(), s.device_code.as_str()),
        ("https://idp/x", "DC")
    );
    assert_eq!(s.interval.as_millis(), 1000, "clamped to a second");
    assert_eq!(s.expires_in.as_secs(), 30);
    let d = auth::interpret_pairing_start(
        200,
        br#"{"authUrl":"a","deviceCode":"b","intervalSeconds":"x"}"#,
        "f",
    )
    .unwrap();
    assert_eq!((d.interval.as_secs(), d.expires_in.as_secs()), (2, 600));
    for (st, body) in [
        (
            404,
            &br#"{"error":"no identity provider is configured"}"#[..],
        ),
        (502, br#"{}"#),
        (200, br#"{"authUrl":1,"deviceCode":"b"}"#),
        (200, b"x"),
    ] {
        let e = auth::interpret_pairing_start(st, body, auth::PROVIDER_START_ERROR).unwrap_err();
        let want = if st == 404 {
            "no identity provider is configured"
        } else {
            auth::PROVIDER_START_ERROR
        };
        assert_eq!(e.message_or(""), want, "{st}");
    }
    assert_eq!(
        auth::interpret_pair_poll(202, b"{\"status\":\"pending\"}").unwrap(),
        PollStep::Pending
    );
    assert_eq!(
        auth::interpret_pair_poll(200, b"{\"token\":\"T\"}").unwrap(),
        PollStep::Done("T".into())
    );
    for (st, body, msg) in [
        (
            401,
            "{\"error\":\"This sign-in request has expired — try again.\"}".as_bytes(),
            "This sign-in request has expired — try again.",
        ),
        (
            400,
            br#"{"error":"that request is not a sign-in"}"#,
            "that request is not a sign-in",
        ),
        (200, b"{}", auth::GENERIC_ERROR),
        (500, b"<html>", auth::GENERIC_ERROR),
    ] {
        assert_eq!(
            auth::interpret_pair_poll(st, body)
                .unwrap_err()
                .message_or(""),
            msg,
            "{st}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn http_11_the_poll_loop_sleeps_first_retries_transport_errors_and_obeys_cancel_and_deadline()
{
    use std::sync::atomic::Ordering::SeqCst;
    use std::time::Duration;
    let cancel = AtomicBool::new(false);
    let t0 = tokio::time::Instant::now();
    let mut n = 0;
    let end = auth::poll_until(
        Duration::from_secs(2),
        Duration::from_secs(600),
        &cancel,
        || {
            n += 1;
            let k = n;
            async move {
                match k {
                    1 => Ok(PollStep::Pending),
                    2 => Err(NetError::Transport("blip".into())),
                    _ => Ok(PollStep::Done("T")),
                }
            }
        },
    )
    .await;
    assert_eq!(end, PollEnd::Done("T"));
    assert_eq!(
        t0.elapsed(),
        Duration::from_secs(6),
        "a sleep before every poll, the first included"
    );

    // a refusal ends it with the message
    let end: PollEnd<()> = auth::poll_until(
        Duration::from_secs(1),
        Duration::from_secs(60),
        &cancel,
        || async {
            Err(NetError::Status {
                status: 401,
                reason: "denied".into(),
            })
        },
    )
    .await;
    assert_eq!(end, PollEnd::Failed("denied".into()));

    // the deadline passes without an answer
    let t0 = tokio::time::Instant::now();
    let end: PollEnd<()> = auth::poll_until(
        Duration::from_secs(2),
        Duration::from_secs(5),
        &cancel,
        || async { Ok(PollStep::Pending) },
    )
    .await;
    assert_eq!(end, PollEnd::TimedOut);
    assert_eq!(
        t0.elapsed(),
        Duration::from_secs(6),
        "checked before each sleep only: one last poll after the deadline"
    );

    // cancel is noticed after the sleep and nothing is polled
    cancel.store(true, SeqCst);
    let mut polled = false;
    let end: PollEnd<()> = auth::poll_until(
        Duration::from_secs(2),
        Duration::from_secs(600),
        &cancel,
        || {
            polled = true;
            async { Ok(PollStep::Pending) }
        },
    )
    .await;
    assert_eq!(end, PollEnd::Cancelled);
    assert!(!polled);
}

#[tokio::test]
async fn http_11_a_whole_pairing_over_the_wire() {
    let n = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let n2 = n.clone();
    let srv = FakeHttp::start(move |r| match r.path.as_str() {
        "/desktop/oauth/start" => {
            assert_eq!(String::from_utf8_lossy(&r.body), "{}");
            Resp::json(200, "{\"authUrl\":\"https://idp/a\",\"deviceCode\":\"DC\",\"intervalSeconds\":1,\"expiresInSeconds\":30,\"label\":\"Z\"}")
        }
        "/desktop/oauth/token" => {
            assert_eq!(String::from_utf8_lossy(&r.body), "{\"deviceCode\":\"DC\"}");
            if n2.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 1 {
                Resp::json(202, "{\"status\":\"pending\"}")
            } else {
                Resp::json(200, "{\"token\":\"PAIRED\"}")
            }
        }
        _ => Resp::empty(404),
    })
    .await;
    let http = http_for(&srv.origin(), None);
    let start = auth::oidc_pair_start(&http).await.unwrap();
    assert_eq!(start.auth_url, "https://idp/a");
    let cancel = AtomicBool::new(false);
    assert_eq!(
        auth::oidc_pair_run(&http, &start, &cancel).await,
        PollEnd::Done("PAIRED".into())
    );
}

// ---- the bearer ---------------------------------------------------------------------------------------

#[tokio::test]
async fn http_13_the_bearer_is_read_every_call_and_only_goes_to_the_configured_origin() {
    let other = FakeHttp::start(|_| Resp::json(200, "{}")).await;
    let srv = FakeHttp::start(|_| Resp::json(200, "{}")).await;
    let token = SharedToken::new();
    let http = pa_net::Http::new(
        pa_net::Origin::parse(&srv.origin()).unwrap(),
        pa_net::tls::tofu_client_config(&pa_net::tls::TrustStore::default()),
        Arc::new(token.clone()),
    );
    http.get("/a", None).await.unwrap();
    token.set(Some("T1".into()));
    http.get("/b", None).await.unwrap();
    http.get("c", Some("\"etag\"")).await.unwrap();
    token.set(Some(String::new()));
    http.get("/d", None).await.unwrap();
    token.set(Some("T2".into()));
    http.get(&format!("{}/e", srv.origin()), None)
        .await
        .unwrap();
    // an absolute URL on ANOTHER origin goes through verbatim, without the credential (DEV-NET-3)
    http.get(&format!("{}/leak", other.origin()), None)
        .await
        .unwrap();
    let auths: Vec<Option<String>> = srv
        .requests()
        .iter()
        .map(|r| r.header("authorization").map(str::to_owned))
        .collect();
    assert_eq!(
        auths,
        [
            None,
            Some("Bearer T1".into()),
            Some("Bearer T1".into()),
            None,
            Some("Bearer T2".into())
        ]
    );
    assert_eq!(
        srv.requests()[2].path,
        "/c",
        "a path without a slash is joined"
    );
    assert_eq!(srv.requests()[2].header("if-none-match"), Some("\"etag\""));
    assert_eq!(other.requests()[0].header("authorization"), None);
    assert!(
        srv.requests()
            .iter()
            .all(|r| r.header("accept").is_none_or(|a| !a.contains("text/html")))
    );
}

#[tokio::test]
async fn http_13_paths_are_not_re_encoded() {
    let srv = FakeHttp::start(|_| Resp::json(200, "{}")).await;
    let http = http_for(&srv.origin(), None);
    http.get("/assets/tiled/png/src/a b/c.png?v=1", None)
        .await
        .unwrap();
    http.get("/tv/uponu/3%2C4/abcdef", None).await.unwrap();
    http.get("/tv/uponu/3,4/abcdef", None).await.unwrap();
    let paths: Vec<String> = srv.requests().iter().map(|r| r.path.clone()).collect();
    assert_eq!(
        paths,
        [
            "/assets/tiled/png/src/a%20b/c.png?v=1",
            "/tv/uponu/3%2C4/abcdef",
            "/tv/uponu/3,4/abcdef"
        ]
    );
}

// ---- health and sign-out -------------------------------------------------------------------------------

#[tokio::test]
async fn http_02_health_probe() {
    let up = FakeHttp::start(|r| {
        assert_eq!(r.path, "/health");
        assert!(r.header("authorization").is_none(), "no authentication");
        Resp::json(200, "{\"ok\":true}")
    })
    .await;
    assert!(auth::is_server_up(&http_for(&up.origin(), Some("T"))).await);
    let down = FakeHttp::start(|_| Resp::json(503, "{}")).await;
    assert!(!auth::is_server_up(&http_for(&down.origin(), None)).await);
    assert!(!auth::is_server_up(&http_for("http://127.0.0.1:1", None)).await);
}

#[tokio::test]
async fn http_16_sign_out_needs_a_token_and_is_bounded() {
    let srv = FakeHttp::start(|r| {
        assert_eq!(
            (r.method.as_str(), r.path.as_str()),
            ("POST", "/desktop/signout")
        );
        Resp::empty(204)
    })
    .await;
    auth::sign_out(&http_for(&srv.origin(), None))
        .await
        .unwrap();
    assert!(srv.requests().is_empty(), "no token, nothing to revoke");
    auth::sign_out(&http_for(&srv.origin(), Some("T")))
        .await
        .unwrap();
    assert_eq!(srv.requests()[0].header("authorization"), Some("Bearer T"));
    // a black hole: accepts and never answers; the local sign-out must not wait for it
    let hole = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = hole.local_addr().unwrap().port();
    let _keep = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = hole.accept().await {
            held.push(s);
        }
    });
    let t0 = std::time::Instant::now();
    let r = auth::sign_out(&http_for(&format!("http://127.0.0.1:{port}"), Some("T"))).await;
    assert!(matches!(r, Err(NetError::Timeout(_))), "{r:?}");
    assert!(t0.elapsed() < std::time::Duration::from_secs(8));
}

// ---- art and television: the recorded requests ------------------------------------------------------------

struct Recorded {
    name: String,
    method: String,
    path: String,
    sheet: Option<String>,
    tv: Option<String>,
    has_auth: bool,
    body: Vec<u8>,
    status: u16,
    reply: Vec<u8>,
}

fn recorded(file: &str) -> Vec<Recorded> {
    let v = load_fixture(&format!("http/{file}.json"));
    v.as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let r = &e["request"];
            let h = &r["headers"];
            Recorded {
                name: e["name"].as_str().unwrap_or_default().to_owned(),
                method: r["method"].as_str().unwrap().to_owned(),
                path: r["path"].as_str().unwrap().to_owned(),
                sheet: h["x-pixel-sheet"].as_str().map(str::to_owned),
                tv: h["x-pixel-tv"].as_str().map(str::to_owned),
                has_auth: h.get("authorization").is_some(),
                body: body_bytes(&r["body"]),
                status: e["response"]["status"].as_u64().unwrap() as u16,
                reply: match e["response"]["body"]["kind"].as_str() {
                    Some("json") => serde_json::to_vec(&e["response"]["body"]["value"]).unwrap(),
                    _ => body_bytes(&e["response"]["body"]),
                },
            }
        })
        .collect()
}

async fn replay(entries: Vec<Recorded>, pick: fn(&Recorded) -> bool) -> usize {
    let mut replayed = 0;
    for e in entries
        .into_iter()
        .filter(|e| e.method == "POST" && e.has_auth && pick(e))
    {
        // a request with no metadata header cannot be made through the typed client
        if e.path.starts_with("/art/") && e.sheet.is_none()
            || e.path == "/tv/screen" && e.tv.is_none()
        {
            continue;
        }
        let status = e.status;
        let reply = e.reply.clone();
        let srv = FakeHttp::start(move |_| Resp {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: reply.clone(),
        })
        .await;
        let http = http_for(&srv.origin(), Some("REDACTED-BEARER"));
        let result = if let Some(rest) = e.path.strip_prefix("/art/asset/") {
            let (ty, name) = rest.split_once('/').unwrap();
            // the recorded path holds the name already percent-encoded: undo it to call as the app does
            let name = percent_decode(name);
            art::save_asset(
                &http,
                ty,
                &name,
                e.body.clone(),
                e.sheet.as_deref().unwrap(),
            )
            .await
        } else if e.path == "/art/avatar" {
            art::save_avatar(&http, e.body.clone(), e.sheet.as_deref().unwrap()).await
        } else if e.path == "/tv/screen" {
            tv::upload(
                &http,
                "<REDACTED>",
                e.body.clone(),
                e.tv.as_deref().unwrap(),
            )
            .await
        } else if e.path == "/tv/screen/clear" {
            tv::clear(&http, "<REDACTED>").await
        } else {
            continue;
        };
        let sent = srv.requests().pop().expect("the request was made");
        assert_eq!(sent.method, "POST", "{}", e.name);
        assert_eq!(sent.path, e.path, "{}", e.name);
        assert_eq!(
            sent.header("authorization"),
            Some("Bearer REDACTED-BEARER"),
            "{}",
            e.name
        );
        assert_eq!(
            sent.header("x-pixel-sheet"),
            e.sheet.as_deref(),
            "{}",
            e.name
        );
        assert_eq!(sent.header("x-pixel-tv"), e.tv.as_deref(), "{}", e.name);
        assert_eq!(sha256_hex(&sent.body), sha256_hex(&e.body), "{}", e.name);
        if e.path == "/tv/screen" {
            assert_eq!(sent.header("content-type"), Some("image/png"));
        } else if e.path.starts_with("/art/") {
            assert_eq!(
                sent.header("content-type"),
                Some("application/octet-stream")
            );
        }
        // the result: the server's reason, verbatim
        if (200..300).contains(&status) {
            assert!(result.is_ok(), "{}: {result:?}", e.name);
        } else {
            let want = serde_json::from_slice::<Value>(&e.reply).unwrap()["error"]
                .as_str()
                .unwrap()
                .to_owned();
            match result {
                Err(NetError::Status { status: s, reason }) => {
                    assert_eq!(s, status, "{}", e.name);
                    assert_eq!(reason, want, "{}", e.name);
                }
                other => panic!("{}: {other:?}", e.name),
            }
        }
        replayed += 1;
    }
    replayed
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

#[tokio::test]
async fn editors_54_art_saves_equal_the_recorded_requests_and_refusals_are_verbatim() {
    let want = recorded("art")
        .iter()
        .filter(|e| {
            e.method == "POST" && e.has_auth && e.path.starts_with("/art/") && e.sheet.is_some()
        })
        .count();
    let n = replay(recorded("art"), |e| e.path.starts_with("/art/")).await;
    assert_eq!(n, want);
    assert!(n >= 7, "replayed only {n}");
}

#[tokio::test]
async fn editors_65_and_66_television_uploads_equal_the_recorded_requests() {
    let a = replay(recorded("tv"), |e| {
        e.path.starts_with("/tv/") && (e.tv.is_some())
    })
    .await;
    let b = replay(recorded("tv-flow"), |e| e.path.starts_with("/tv/")).await;
    assert!(a >= 2 && b >= 5, "replayed {a} + {b}");
}

#[tokio::test]
async fn editors_55_the_precheck_agrees_with_every_recorded_sheet_refusal() {
    // wherever the server's reason came from the byte-level gate, the precheck gives the same words
    let mut agreed = 0;
    for e in recorded("art") {
        if e.status != 400 || !e.path.starts_with("/art/") {
            continue;
        }
        let want = serde_json::from_slice::<Value>(&e.reply).unwrap()["error"]
            .as_str()
            .unwrap()
            .to_owned();
        let Some(h) = e.sheet.as_deref() else {
            continue;
        };
        // the header gate first, as the server does
        let got = art::precheck_header(h).and_then(|()| {
            let meta: Value = serde_json::from_str(h).unwrap();
            let dim = |k: &str, d: u32| meta["spec"]["frame"][k].as_u64().map_or(d, |v| v as u32);
            art::precheck_sheet(&e.body, (dim("w", 16), dim("h", 32)))
        });
        match want.as_str() {
            "not a PNG" | "sheet metadata too long" | "sheet metadata is not JSON" => {
                assert_eq!(got, Err(want.clone()), "{}", e.name);
                agreed += 1;
            }
            w if w.contains("is not a whole number of") => {
                assert_eq!(got, Err(want.clone()), "{}", e.name);
                agreed += 1;
            }
            _ => {}
        }
    }
    assert!(agreed >= 4, "agreed on {agreed}");
    // the television gate
    for e in recorded("tv-flow") {
        if e.status != 400 || e.path != "/tv/screen" {
            continue;
        }
        let want = serde_json::from_slice::<Value>(&e.reply).unwrap()["error"]
            .as_str()
            .unwrap()
            .to_owned();
        let Some(h) = e.tv.as_deref() else { continue };
        let meta: Value = serde_json::from_str(h).unwrap();
        let delays = meta["delays"].as_array().unwrap().len() as u32;
        let (w, hh) = (
            meta["frameW"].as_u64().unwrap() as u32,
            meta["frameH"].as_u64().unwrap() as u32,
        );
        if want == "bad frame count" {
            assert_eq!(delays, 0);
            continue;
        }
        assert_eq!(
            tv::precheck_upload(&e.body, w, hh, delays),
            Err(want.clone()),
            "{}",
            e.name
        );
    }
}

#[tokio::test]
async fn http_24_a_thrown_request_has_the_callers_fallback_text() {
    let dead = http_for("http://127.0.0.1:1", Some("T"));
    let e = art::save_avatar(&dead, vec![1], "{\"name\":\"x\"}")
        .await
        .unwrap_err();
    assert!(matches!(e, NetError::Transport(_)));
    assert!(!e.message_or("could not reach the server").is_empty());
    // a status with no JSON body falls back to HTTP <status>
    let srv = FakeHttp::start(|_| Resp {
        status: 413,
        headers: vec![],
        body: b"<html>too big</html>".to_vec(),
    })
    .await;
    let http = http_for(&srv.origin(), Some("T"));
    match art::save_avatar(&http, vec![1], "{}").await {
        Err(NetError::Status {
            status: 413,
            reason,
        }) => assert_eq!(reason, "HTTP 413"),
        other => panic!("{other:?}"),
    }
}

// ---- account, SSO, admin, arcade, config ------------------------------------------------------------------

#[tokio::test]
async fn http_27_two_factor_settings_calls() {
    let srv = FakeHttp::start(|r| match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/account/totp") => Resp::json(200, "{\"enabled\":true,\"pending\":false,\"recoveryCodesLeft\":7,\"hasPassword\":true}"),
        ("POST", "/account/totp/setup") => Resp::json(200, "{\"secret\":\"ABCD\",\"uri\":\"otpauth://x\",\"qrSvg\":\"<svg/>\"}"),
        ("POST", "/account/totp/enable") => {
            let b = rt_json(r);
            if b["code"] == "000000" {
                Resp::json(400, "{\"error\":\"That code is not right — check the time on your phone and try the next one.\"}")
            } else {
                Resp::json(200, "{\"ok\":true,\"recoveryCodes\":[\"aaaaa-bbbbb\",\"ccccc-ddddd\"]}")
            }
        }
        ("POST", "/account/totp/disable") => Resp::json(403, "{}"),
        ("POST", "/account/totp/recovery") => Resp::json(200, "{\"ok\":true,\"recoveryCodes\":[\"x\"]}"),
        _ => Resp::empty(404),
    })
    .await;
    let http = http_for(&srv.origin(), Some("T"));
    let st = account::totp_status(&http).await.unwrap();
    assert_eq!(
        (
            st.enabled,
            st.pending,
            st.recovery_codes_left,
            st.has_password
        ),
        (true, false, 7, true)
    );
    let s = account::totp_setup(&http).await.unwrap();
    assert_eq!(
        (s.secret.as_str(), s.uri.as_str(), s.qr_svg.as_str()),
        ("ABCD", "otpauth://x", "<svg/>")
    );
    assert_eq!(
        account::totp_enable(&http, "000000", "pw")
            .await
            .unwrap_err(),
        "That code is not right — check the time on your phone and try the next one."
    );
    assert_eq!(
        account::totp_enable(&http, "123456", "pw").await.unwrap(),
        ["aaaaa-bbbbb", "ccccc-ddddd"]
    );
    assert_eq!(
        account::totp_disable(&http, "1", "pw").await.unwrap_err(),
        account::DIDNT_WORK
    );
    assert_eq!(
        account::totp_recovery(&http, "1", "pw").await.unwrap(),
        ["x"]
    );
    account::totp_cancel(&http).await;
    let enable = srv
        .requests()
        .into_iter()
        .find(|r| r.path == "/account/totp/enable")
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&enable.body),
        "{\"code\":\"000000\",\"password\":\"pw\"}"
    );
    assert_eq!(enable.header("content-type"), Some("application/json"));
    // an unreachable server answers with the dialog's own text, and the status hides the block
    let dead = http_for("http://127.0.0.1:1", Some("T"));
    assert_eq!(
        account::totp_enable(&dead, "1", "p").await.unwrap_err(),
        account::UNREACHABLE
    );
    assert!(account::totp_status(&dead).await.is_none());
    // setup refused: the server's text, else the fallback
    let srv =
        FakeHttp::start(|_| Resp::json(409, "{\"error\":\"Two-factor sign-in is already on.\"}"))
            .await;
    assert_eq!(
        account::totp_setup(&http_for(&srv.origin(), None))
            .await
            .unwrap_err(),
        "Two-factor sign-in is already on."
    );
    let srv = FakeHttp::start(|_| Resp::json(200, "{\"secret\":\"S\"}")).await;
    assert_eq!(
        account::totp_setup(&http_for(&srv.origin(), None))
            .await
            .unwrap_err(),
        "Could not start the setup."
    );
}

#[tokio::test]
async fn http_28_sso_link_calls() {
    let srv = FakeHttp::start(|r| match r.path.as_str() {
        "/auth/oauth/link/status" => Resp::json(200, "{\"enabled\":true,\"label\":\"Zitadel\",\"linked\":true,\"connectedAt\":\"2026-01-01\",\"canDisconnect\":false,\"disconnectBlockedReason\":\"no password\"}"),
        "/auth/oauth/link/start" => {
            assert!(r.body.is_empty() && r.header("content-type").is_none(), "no body, no content type");
            Resp::json(409, "{\"error\":\"This account is already connected to Zitadel.\"}")
        }
        "/auth/oauth/link/poll" => match rt_json(r)["deviceCode"].as_str().unwrap() {
            "wait" => Resp::json(202, "{\"status\":\"pending\"}"),
            "done" => Resp::json(200, "{\"status\":\"linked\"}"),
            "other2xx" => Resp::json(204, ""),
            _ => Resp::json(400, "{\"error\":\"That account no longer exists.\"}"),
        },
        "/auth/oauth/link/disconnect" => Resp::json(400, "{\"error\":\"nope\"}"),
        _ => Resp::empty(404),
    })
    .await;
    let http = http_for(&srv.origin(), Some("T"));
    let st = account::sso_status(&http).await.unwrap();
    assert!(st.enabled && st.linked && !st.can_disconnect);
    assert_eq!(st.disconnect_blocked_reason.as_deref(), Some("no password"));
    assert_eq!(
        account::sso_start(&http).await.unwrap_err(),
        "This account is already connected to Zitadel."
    );
    assert_eq!(
        account::sso_poll(&http, "wait").await.unwrap(),
        PollStep::Pending
    );
    assert_eq!(
        account::sso_poll(&http, "done").await.unwrap(),
        PollStep::Done(())
    );
    assert_eq!(
        account::sso_poll(&http, "other2xx").await.unwrap(),
        PollStep::Done(())
    );
    assert_eq!(
        account::sso_poll(&http, "gone")
            .await
            .unwrap_err()
            .message_or(""),
        "That account no longer exists."
    );
    assert_eq!(account::sso_disconnect(&http).await.unwrap_err(), "nope");
    // a thrown disconnect shows the fallback (the original showed nothing)
    assert_eq!(
        account::sso_disconnect(&http_for("http://127.0.0.1:1", None))
            .await
            .unwrap_err(),
        account::DISCONNECT_FAILED
    );
}

#[tokio::test]
async fn http_29_admin_arcade_and_config_routes() {
    let srv = FakeHttp::start(|r| match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/admin/users") => Resp::json(200, "{\"users\":[]}"),
        ("POST", "/admin/users") => {
            assert_eq!(r.header("content-type"), Some("application/json"));
            Resp::json(400, "{\"error\":\"bad\"}")
        }
        ("DELETE", "/admin/users/a%20b") => {
            assert!(
                r.header("content-type").is_none(),
                "no body, no content type"
            );
            Resp::json(200, "{\"ok\":true}")
        }
        ("GET", "/admin/zones") => Resp::json(403, "{\"error\":\"forbidden\"}"),
        ("GET", "/arcade/catalog") => {
            assert!(r.header("authorization").is_none());
            Resp::json(200, "{\"games\":[{\"id\":\"a\"}]}")
        }
        ("GET", "/arcade/allowed-games?zone=up%20onu&cabinet=3%2C4") => {
            assert!(r.header("authorization").is_none());
            Resp::json(200, "{\"gameIds\":[\"a\",\"b\"]}")
        }
        ("GET", "/arcade/content/x%20y.jsdos?v=2") => Resp {
            status: 200,
            headers: vec![],
            body: b"PK\x03\x04".to_vec(),
        },
        ("GET", "/arcade/content/missing") => Resp::empty(404),
        ("GET", "/mumble/config") => {
            Resp::json(200, "{\"host\":\"m\",\"port\":1,\"channel\":null}")
        }
        ("GET", "/timetracking/config") => Resp::json(401, "{\"error\":\"unauthorized\"}"),
        _ => Resp::empty(404),
    })
    .await;
    let http = http_for(&srv.origin(), Some("T"));
    assert_eq!(
        admin::call(&http, "GET", "/admin/users", None)
            .await
            .unwrap(),
        json!({"users":[]})
    );
    let r = admin::call_raw(&http, "POST", "/admin/users", Some(&json!({"loginId":"a"}))).await;
    assert_eq!(
        (r.ok, r.status, r.error.as_deref()),
        (false, 400, Some("bad"))
    );
    assert_eq!(
        admin::call(&http, "DELETE", "/admin/users/a%20b", None)
            .await
            .unwrap(),
        json!({"ok":true})
    );
    match admin::call(&http, "GET", "/admin/zones", None).await {
        Err(NetError::Status {
            status: 403,
            reason,
        }) => assert_eq!(reason, "forbidden"),
        other => panic!("{other:?}"),
    }
    let dead = http_for("http://127.0.0.1:1", Some("T"));
    let r = admin::call_raw(&dead, "GET", "/admin/users", None).await;
    assert_eq!((r.ok, r.status), (false, 0));
    assert!(r.data.is_none() && r.error.is_some());
    assert_eq!(
        routes::arcade::catalog(&http).await.unwrap()["games"][0]["id"],
        "a"
    );
    assert_eq!(
        routes::arcade::allowed_games(&http, "up onu", "3,4")
            .await
            .unwrap(),
        ["a", "b"]
    );
    assert_eq!(
        routes::arcade::content(&http, "/arcade/content/x%20y.jsdos?v=2")
            .await
            .unwrap(),
        b"PK\x03\x04"
    );
    assert!(matches!(
        routes::arcade::content(&http, "/arcade/content/missing").await,
        Err(NetError::Status { status: 404, .. })
    ));
    let anon = http_for(&srv.origin(), None);
    let m = routes::mumble_suggestion(&routes::mumble_config(&http).await.unwrap()).unwrap();
    assert_eq!((m.host.as_str(), m.port, m.channel), ("m", 1, None));
    assert!(matches!(
        routes::timetracking_config(&anon).await,
        Err(NetError::Unauthorized)
    ));
}
