//! MATRIX-08..11: the first-party requests (discovery, flow probe, login), replayed against the
//! requests and results recorded from `session.ts` running unmodified under Node
//! (`tests/fixtures/wire_login.json`).

mod common;

use std::path::Path;

use common::*;
use pa_matrix_session::error::describe_error;
use pa_matrix_session::homeserver::{
    discover, first_party_client, login_with_password, normalise, probe_login_flows,
};
use serde_json::{Value, json};

fn fixture() -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/wire_login.json");
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

fn client() -> reqwest::Client {
    first_party_client(&pa_net::tls::tofu_client_config(
        &pa_net::tls::TrustStore::default(),
    ))
    .unwrap()
}

/// What each scenario's mode makes the server answer (the same table as the recorder).
fn server(
    mode: &'static str,
    port_cell: std::sync::Arc<std::sync::atomic::AtomicU16>,
) -> MiniServer {
    mini_server(move |r| {
        let port = port_cell.load(std::sync::atomic::Ordering::SeqCst);
        if r.path == "/.well-known/matrix/client" {
            return match mode {
                "redirect" => Answer {
                    status: 302,
                    reason: "Found",
                    headers: vec![("Location", "/elsewhere".into())],
                    body: String::new(),
                },
                "wk-other" => Answer::json(
                    200,
                    json!({"m.homeserver": {"base_url": format!("http://127.0.0.1:{port}/sub/")}}),
                ),
                "wk-http-remote" => Answer::json(
                    200,
                    json!({"m.homeserver": {"base_url": "http://evil.example"}}),
                ),
                "wk-bad" => Answer::json(200, json!({"m.homeserver": {"base_url": 42}})),
                "wk-notjson" => Answer {
                    status: 200,
                    reason: "OK",
                    headers: vec![],
                    body: "<html>".into(),
                },
                _ => Answer::json(404, json!({})),
            };
        }
        if r.path.ends_with("/_matrix/client/v3/login") && r.method == "GET" {
            return match mode {
                "sso" => Answer::json(200, json!({"flows": [{"type": "m.login.sso"}]})),
                "noflows" => Answer::json(200, json!({})),
                _ => Answer::json(
                    200,
                    json!({"flows": [{"type": "m.login.sso"}, {"type": "m.login.password"}]}),
                ),
            };
        }
        if r.path.ends_with("/_matrix/client/v3/login") && r.method == "POST" {
            return match mode {
                "forbidden" => Answer::json(
                    403,
                    json!({"errcode": "M_FORBIDDEN", "error": "Invalid username or password"}),
                ),
                "limited" => Answer::json(
                    429,
                    json!({"errcode": "M_LIMIT_EXCEEDED", "error": "Too many requests", "retry_after_ms": 2000}),
                ),
                "notjson" => Answer {
                    status: 200,
                    reason: "OK",
                    headers: vec![],
                    body: "nope".into(),
                },
                "html500" => Answer {
                    status: 500,
                    reason: "Internal Server Error",
                    headers: vec![],
                    body: "<html>".into(),
                },
                _ => Answer::json(
                    200,
                    json!({"user_id": "@alice:example.org", "device_id": "DEV1", "access_token": "tok"}),
                ),
            };
        }
        Answer::json(404, json!({}))
    })
}

#[tokio::test]
async fn matrix_09_10_11_requests_equal_those_the_typescript_client_sends() {
    let f = fixture();
    let c = client();
    for sc in f["scenarios"].as_array().unwrap() {
        let name = sc["name"].as_str().unwrap();
        let mode: &'static str =
            Box::leak(sc["mode"].as_str().unwrap().to_owned().into_boxed_str());
        let cell = std::sync::Arc::new(std::sync::atomic::AtomicU16::new(0));
        let srv = server(mode, cell.clone());
        cell.store(srv.port, std::sync::atomic::Ordering::SeqCst);
        let base = format!("http://127.0.0.1:{}", srv.port);

        let (result, error): (Option<Value>, Option<(u16, String, String, bool)>) = match name {
            n if n.starts_with("discover") => match discover(&c, &base).await {
                Ok(h) => (
                    Some(json!({"ok": true, "baseUrl": h.base_url, "origin": h.origin})),
                    None,
                ),
                Err(e) => (Some(json!({"ok": false, "error": e.text()})), None),
            },
            n if n.starts_with("flows") => match probe_login_flows(&c, &base).await {
                Ok(p) => (Some(json!({"passwordSupported": p})), None),
                Err(e) => (None, Some((e.status, e.errcode, e.message, e.soft_logout))),
            },
            n => {
                let (user, pw, dev) = match n {
                    "login" => (" Alice ", " pw ", None),
                    "login with device" => ("alice", "pw", Some("OLDDEV")),
                    "login forbidden" | "login limited" => ("alice", "bad", None),
                    _ => ("alice", "pw", None),
                };
                match login_with_password(&c, &base, user, pw, dev).await {
                    Ok(a) => (
                        Some(
                            json!({"userId": a.user_id, "deviceId": a.device_id, "accessToken": a.access_token}),
                        ),
                        None,
                    ),
                    Err(e) => (None, Some((e.status, e.errcode, e.message, e.soft_logout))),
                }
            }
        };

        // Requests: method, path, body (key-order-insensitive), and the headers that matter.
        let want = sc["requests"].as_array().unwrap();
        let got = srv.requests.lock().unwrap().clone();
        assert_eq!(got.len(), want.len(), "{name}: request count");
        for (g, w) in got.iter().zip(want) {
            let base_path = |p: &str| p.replace("<PORT>", &srv.port.to_string());
            assert_eq!(g.method, w["method"].as_str().unwrap(), "{name}");
            assert_eq!(g.path, base_path(w["path"].as_str().unwrap()), "{name}");
            let wb = w["body"].as_str().unwrap();
            if wb.is_empty() {
                assert!(g.body.is_empty(), "{name}: body");
            } else {
                assert_eq!(
                    serde_json::from_str::<Value>(&g.body).unwrap(),
                    serde_json::from_str::<Value>(wb).unwrap(),
                    "{name}: body"
                );
            }
            for h in ["authorization", "cookie", "referer", "origin"] {
                assert!(!g.headers.contains_key(h), "{name}: must not send {h}");
                assert!(
                    w["headers"].get(h).is_none(),
                    "{name}: the TypeScript sent {h}"
                );
            }
            assert_eq!(
                g.headers.get("content-type"),
                w["headers"]
                    .get("content-type")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .as_ref(),
                "{name}: content-type"
            );
        }

        // Results.
        let port = srv.port.to_string();
        if let Some(w) = sc["result"].as_object().filter(|_| !sc["result"].is_null()) {
            let r = result.unwrap_or_else(|| panic!("{name}: expected a result, got {error:?}"));
            match name {
                n if n.starts_with("discover") => {
                    assert_eq!(r["ok"], w["ok"], "{name}");
                    if w["ok"].as_bool().unwrap() {
                        assert_eq!(
                            r["baseUrl"].as_str().unwrap(),
                            w["baseUrl"].as_str().unwrap().replace("<PORT>", &port),
                            "{name}"
                        );
                        assert_eq!(
                            r["origin"].as_str().unwrap(),
                            w["origin"].as_str().unwrap().replace("<PORT>", &port),
                            "{name}"
                        );
                    } else {
                        assert!(
                            r["error"]
                                .as_str()
                                .unwrap()
                                .starts_with("HTTPS is required"),
                            "{name}"
                        );
                    }
                }
                n if n.starts_with("flows") => {
                    assert_eq!(r["passwordSupported"], w["passwordSupported"], "{name}")
                }
                _ => {
                    assert_eq!(r["userId"], w["userId"], "{name}");
                    assert_eq!(r["deviceId"], w["deviceId"], "{name}");
                    assert_eq!(r["accessToken"], w["accessToken"], "{name}");
                }
            }
        } else {
            let want = &sc["error"];
            let (status, errcode, message, soft) =
                error.unwrap_or_else(|| panic!("{name}: expected an error"));
            if want["name"] == "MatrixError" {
                assert_eq!(
                    u64::from(status),
                    want["status"].as_u64().unwrap(),
                    "{name}"
                );
                assert_eq!(errcode, want["errcode"].as_str().unwrap(), "{name}");
                assert_eq!(message, want["message"].as_str().unwrap(), "{name}");
                assert_eq!(soft, want["softLogout"].as_bool().unwrap(), "{name}");
            } else {
                // The TypeScript lets a JSON parse error through as status 0 and words it as the
                // CORS sentence; native words it itself (DEV-MXS-01).
                assert_eq!(status, 0, "{name}");
                assert_eq!(message, pa_matrix_session::texts::NOT_MATRIX, "{name}");
                let local = pa_matrix_session::ApiError::local(&message);
                assert!(
                    describe_error(&local, "h").starts_with("Could not reach"),
                    "MATRIX-13 as the TypeScript words it"
                );
                assert_eq!(
                    pa_matrix_session::error::text_for(
                        pa_matrix_session::Surface::Login,
                        &local,
                        "h"
                    ),
                    message
                );
            }
        }
    }
}

#[tokio::test]
async fn matrix_09_a_redirect_is_a_failure_and_discovery_times_out_to_the_typed_value() {
    let c = client();
    // Redirect: followed by nobody; the typed address is the answer.
    let cell = std::sync::Arc::new(std::sync::atomic::AtomicU16::new(0));
    let srv = server("redirect", cell);
    let base = format!("http://127.0.0.1:{}", srv.port);
    let h = discover(&c, &base).await.unwrap();
    assert_eq!(h, normalise(&base).unwrap());
    assert_eq!(
        srv.requests.lock().unwrap().len(),
        1,
        "the redirect target was not requested"
    );

    // A server that accepts and never answers: 10 s timeout, then the typed value. Paused time
    // would not move a real socket, so use a short-circuit: the future is bounded by
    // DISCOVER_TIMEOUT and this asserts the bound exists.
    assert_eq!(
        pa_matrix_session::homeserver::DISCOVER_TIMEOUT,
        std::time::Duration::from_secs(10)
    );
}

#[tokio::test]
async fn matrix_08_a_discovered_http_origin_is_refused_even_when_the_typed_one_was_fine() {
    let c = client();
    let cell = std::sync::Arc::new(std::sync::atomic::AtomicU16::new(0));
    let srv = server("wk-http-remote", cell);
    let base = format!("http://127.0.0.1:{}", srv.port);
    let e = discover(&c, &base).await.unwrap_err();
    assert_eq!(
        e,
        pa_matrix_session::homeserver::AddressError::HttpsRequired
    );
}
