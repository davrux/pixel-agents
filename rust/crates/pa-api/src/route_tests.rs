//! Route tests through the real router (`tower::ServiceExt::oneshot`) — ports of
//! `auth.desktop.int.test.ts`, `authThrottle.int.test.ts`, `totp.int.test.ts`,
//! `artSaveApi.int.test.ts`, `artPayload.int.test.ts`, `tvScreen.int.test.ts`, the meeting-room
//! and admin checks, and the gate.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};

use crate::bus::ControlEvent;
use crate::testing::*;

fn totp_now(secret: &str) -> String {
    let key = crate::totp::base32_decode(secret).unwrap();
    crate::totp::hotp(&key, (crate::db::now_ms() as u64) / 30_000)
}

#[tokio::test]
async fn desktop_token_password_and_register() {
    let st = state_with(|c| c.admin_token = Some("tok".into()));
    user(&st, "ann", false);
    let r = send(
        &st,
        json_req(
            "POST",
            "/desktop/token",
            None,
            json!({"username": "ANN", "password": "password1"}),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let token = r.json()["token"].as_str().unwrap().to_owned();
    // The bearer is a session: the gated GET accepts it.
    let me = send(
        &st,
        req("GET", "/account/totp", None)
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(me.status, StatusCode::OK);
    let bad = send(
        &st,
        json_req(
            "POST",
            "/desktop/token",
            None,
            json!({"username": "ann", "password": "nope"}),
        ),
    )
    .await;
    assert_eq!(bad.status, StatusCode::UNAUTHORIZED);
    // A token makes it a registration: a new admin account.
    let reg = send(
        &st,
        json_req(
            "POST",
            "/desktop/token",
            None,
            json!({"username": "bob", "password": "secret12", "token": "tok"}),
        ),
    )
    .await;
    assert_eq!(reg.status, StatusCode::OK);
    assert!(st.users.get("bob").unwrap().is_admin);
    let wrong = send(
        &st,
        json_req(
            "POST",
            "/desktop/token",
            None,
            json!({"username": "cid", "password": "secret12", "token": "x"}),
        ),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    // Sign-out is idempotent.
    let out = send(
        &st,
        req("POST", "/desktop/signout", None)
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    assert!(st.auth.session_user(&token).is_none());
}

#[tokio::test]
async fn register_refuses_without_a_configured_token() {
    let st = state();
    let r = send(
        &st,
        req("POST", "/register", None)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from("username=x&password=secret12&token=anything"))
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert!(st.users.get("x").is_none());
}

#[tokio::test]
async fn login_throttle_and_token_guess_throttle() {
    let st = state_with(|c| c.admin_token = Some("right".into()));
    user(&st, "ann", false);
    for _ in 0..10 {
        let r = send(
            &st,
            json_req(
                "POST",
                "/desktop/token",
                None,
                json!({"username": "ann", "password": "bad"}),
            ),
        )
        .await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    }
    let r = send(
        &st,
        json_req(
            "POST",
            "/desktop/token",
            None,
            json!({"username": "ann", "password": "password1"}),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "even the right password waits");
    // Token guesses are counted globally: varying the login id does not buy fresh budget.
    for i in 0..20 {
        let body = json!({"username": format!("a{i}"), "password": "secret12", "token": "wrong"});
        send(&st, json_req("POST", "/desktop/token", None, body)).await;
    }
    let r = send(
        &st,
        json_req(
            "POST",
            "/desktop/token",
            None,
            json!({"username": "zz", "password": "secret12", "token": "right"}),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn totp_enrol_login_and_disable() {
    let st = state();
    let sid = user(&st, "ann", false);
    let setup = send(&st, empty("POST", "/account/totp/setup", Some(&sid))).await;
    assert_eq!(setup.status, StatusCode::OK);
    let secret = setup.json()["secret"].as_str().unwrap().to_owned();
    assert!(setup.json()["qrSvg"].as_str().unwrap().contains("<svg"));
    // The password is required to finish.
    let no_pw = send(
        &st,
        json_req(
            "POST",
            "/account/totp/enable",
            Some(&sid),
            json!({"code": totp_now(&secret)}),
        ),
    )
    .await;
    assert_eq!(no_pw.status, StatusCode::FORBIDDEN);
    let on = send(
        &st,
        json_req(
            "POST",
            "/account/totp/enable",
            Some(&sid),
            json!({"password": "password1", "code": totp_now(&secret)}),
        ),
    )
    .await;
    assert_eq!(on.status, StatusCode::OK);
    let codes: Vec<String> = serde_json::from_value(on.json()["recoveryCodes"].clone()).unwrap();
    assert_eq!(codes.len(), 10);
    // A password login now owes the second factor: a ticket, never a session.
    let r = send(
        &st,
        json_req(
            "POST",
            "/desktop/token",
            None,
            json!({"username": "ann", "password": "password1"}),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.json()["totpRequired"], true);
    let ticket = r.json()["ticket"].as_str().unwrap().to_owned();
    // The code just used for enabling is spent: a step is accepted once.
    let replay = send(
        &st,
        json_req(
            "POST",
            "/desktop/token/totp",
            None,
            json!({"ticket": ticket, "code": totp_now(&secret)}),
        ),
    )
    .await;
    assert_eq!(replay.status, StatusCode::UNAUTHORIZED);
    assert_eq!(replay.json()["ticketAlive"], true);
    let ok = send(
        &st,
        json_req(
            "POST",
            "/desktop/token/totp",
            None,
            json!({"ticket": ticket, "code": codes[0]}),
        ),
    )
    .await;
    assert_eq!(ok.status, StatusCode::OK, "a recovery code works");
    // Disabling needs the password AND a factor.
    let no_code = send(
        &st,
        json_req(
            "POST",
            "/account/totp/disable",
            Some(&sid),
            json!({"password": "password1"}),
        ),
    )
    .await;
    assert_eq!(no_code.status, StatusCode::FORBIDDEN);
    let off = send(
        &st,
        json_req(
            "POST",
            "/account/totp/disable",
            Some(&sid),
            json!({"password": "password1", "code": codes[1]}),
        ),
    )
    .await;
    assert_eq!(off.status, StatusCode::OK);
    assert!(!st.auth.totp_enabled("ann"));
}

#[tokio::test]
async fn the_gate_refuses_anonymous_gets_and_offers_the_login_page() {
    let st = state();
    let r = send(&st, empty("GET", "/art/character/char_0", None)).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let nav = send(
        &st,
        req("GET", "/art/character/char_0", None)
            .header("accept", "text/html")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(nav.status, StatusCode::OK);
    assert!(nav.text().contains("action=\"/login\""));
    assert_eq!(send(&st, empty("GET", "/login", None)).await.status, StatusCode::OK);
    assert_eq!(send(&st, empty("GET", "/health", None)).await.status, StatusCode::OK);
    // A disabled account's session dies at once.
    let sid = user(&st, "ann", false);
    st.users.set_disabled("ann", true);
    assert_eq!(
        send(&st, empty("GET", "/art/character/char_0", Some(&sid)))
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
}

fn sheet_png(w: u32, h: u32) -> Vec<u8> {
    let px: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, 9, 9, 255]).collect();
    crate::art::sheet_png::encode_rgba(&px, w, h).unwrap()
}

#[tokio::test]
async fn avatar_save_and_serve() {
    let st = state();
    let sid = user(&st, "ann", false);
    let mut bus = st.bus.subscribe();
    let post = |sid: Option<&str>, meta: &str, body: Vec<u8>| {
        req("POST", "/art/avatar", sid)
            .header("x-pixel-sheet", meta)
            .body(Body::from(body))
            .unwrap()
    };
    assert_eq!(
        send(&st, post(None, "{\"name\":\"A\"}", sheet_png(16, 32)))
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    let bad = send(&st, post(Some(&sid), "{\"name\":\"A\"}", b"not a png".to_vec())).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.json()["error"], "not a PNG");
    let spec = r#"{"name":" Ann ","spec":{"frame":{"w":16,"h":32},"tracks":[{"name":"walk","frames":3,"play":"pingpong"}]},"isAdmin":true}"#;
    let ok = send(&st, post(Some(&sid), spec, sheet_png(48, 128))).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.text());
    assert_eq!(
        bus.try_recv().unwrap(),
        ControlEvent::AvatarChanged { user_id: "ann".into() }
    );
    let row = st.app.player_avatar("ann").unwrap();
    assert_eq!(row.meta["name"], "Ann");
    assert!(
        row.meta.get("isAdmin").is_none(),
        "unknown header fields have nowhere to go"
    );
    assert_eq!(row.meta["dirs"], json!(["down", "up", "right", "left"]));
    // Served behind the session, with an immutable ETag.
    let get = send(&st, empty("GET", "/art/character/pa:ann?v=1", Some(&sid))).await;
    assert_eq!(get.status, StatusCode::OK);
    let etag = get.headers["etag"].to_str().unwrap().to_owned();
    assert!(get.headers["cache-control"].to_str().unwrap().contains("immutable"));
    let again = send(
        &st,
        req("GET", "/art/character/pa:ann", Some(&sid))
            .header("if-none-match", etag)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
    // A spec whose tracks do not sum to the frames is refused.
    let bad_spec =
        r#"{"name":"A","spec":{"frame":{"w":16,"h":32},"tracks":[{"name":"walk","frames":2,"play":"loop"}]}}"#;
    assert_eq!(
        send(&st, post(Some(&sid), bad_spec, sheet_png(48, 32))).await.status,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn gallery_saves_need_an_admin_and_reach_the_roster() {
    let st = state();
    let user_sid = user(&st, "ann", false);
    let admin_sid = user(&st, "root", true);
    let post = |sid: &str| {
        req("POST", "/art/asset/pet/dog_0", Some(sid))
            .header("x-pixel-sheet", "{\"name\":\"Rex\"}")
            .body(Body::from(sheet_png(96, 64)))
            .unwrap()
    };
    assert_eq!(send(&st, post(&user_sid)).await.status, StatusCode::FORBIDDEN);
    let ok = send(&st, post(&admin_sid)).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.text());
    let pets = st.bundle.merged().pet_sprites_loaded();
    assert_eq!(pets["dogs"][0]["name"], "Rex");
    let url = pets["dogs"][0]["url"].as_str().unwrap().to_owned();
    assert_eq!(
        send(&st, empty("GET", &url, Some(&user_sid))).await.status,
        StatusCode::OK
    );
    let bad = req("POST", "/art/asset/pet/..%2Fx", Some(&admin_sid))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&st, bad).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn tv_ticket_upload_and_capability_url() {
    let st = state();
    let sid = user(&st, "ann", false);
    let other = user(&st, "bob", false);
    let ticket = st.tv_tickets.issue("ann", "uponu", "3,4");
    let meta = json!({"ticket": ticket, "frameW": 32, "frameH": 24, "delays": [100, 5]}).to_string();
    let upload = |sid: &str, meta: &str| {
        req("POST", "/tv/screen", Some(sid))
            .header("x-pixel-tv", meta)
            .body(Body::from(sheet_png(64, 24)))
            .unwrap()
    };
    // The ticket belongs to the account it was issued to.
    assert_eq!(send(&st, upload(&other, &meta)).await.status, StatusCode::FORBIDDEN);
    let ok = send(&st, upload(&sid, &meta)).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.text());
    assert_eq!(
        send(&st, upload(&sid, &meta)).await.status,
        StatusCode::FORBIDDEN,
        "spent on success"
    );
    let screens = crate::tv::store::list(&st.db, "uponu");
    assert_eq!(
        screens[0].delays,
        vec![100, 100],
        "a delay at or under 10 ms is the default"
    );
    let src = crate::tv::tv_screen_src("uponu", "3,4", &screens[0].hash);
    assert_eq!(send(&st, empty("GET", &src, Some(&sid))).await.status, StatusCode::OK);
    assert_eq!(
        send(&st, empty("GET", &src, None)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let stale = crate::tv::tv_screen_src("uponu", "3,4", "0123456789abcdef01234567");
    assert_eq!(
        send(&st, empty("GET", &stale, Some(&sid))).await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn meeting_room_join_mints_for_guests_with_the_password() {
    let st = state_with(|c| {
        c.livekit = Some(crate::meeting::LiveKitConfig {
            url: "wss://lk".into(),
            api_key: "k".into(),
            api_secret: "s".into(),
            prefix: Some("ns".into()),
        })
    });
    user(&st, "ann", false);
    let rooms = crate::meeting::store::MeetingRoomStore::new(st.db.clone());
    let room = rooms.create("ann", 60_000, "Standup", Some("longpassword")).unwrap();
    let info = send(&st, empty("GET", &format!("/meet/{}/info", room.slug), None)).await;
    assert_eq!(info.json()["needsPassword"], true);
    let wrong = send(
        &st,
        json_req(
            "POST",
            &format!("/meet/{}/join", room.slug),
            None,
            json!({"name": "Guest", "password": "x"}),
        ),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    let ok = send(
        &st,
        json_req(
            "POST",
            &format!("/meet/{}/join", room.slug),
            None,
            json!({"name": "Guest", "password": "longpassword"}),
        ),
    )
    .await;
    assert_eq!(ok.status, StatusCode::OK);
    assert_eq!(
        ok.json()["room"],
        format!("ns-meet-{}", room.slug).replace(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_', "-")
    );
    assert!(!ok.text().contains("\"s\""), "the secret never reaches a client");
    // The owner disabled: the room is gone for everyone.
    st.users.set_disabled("ann", true);
    let gone = send(&st, empty("GET", &format!("/meet/{}/info", room.slug), None)).await;
    assert_eq!(gone.json()["exists"], false);
}

#[tokio::test]
async fn admin_protects_the_last_admin_and_cascades_deletes() {
    let st = state();
    let root = user(&st, "root", true);
    let ann = user(&st, "ann", false);
    assert_eq!(
        send(&st, empty("GET", "/admin/users", Some(&ann))).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&st, empty("GET", "/admin/users", None)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let demote = send(
        &st,
        json_req("PATCH", "/admin/users/root", Some(&root), json!({"role": "user"})),
    )
    .await;
    assert_eq!(demote.status, StatusCode::CONFLICT);
    let me = send(&st, empty("DELETE", "/admin/users/root", Some(&root))).await;
    assert_eq!(me.status, StatusCode::CONFLICT);
    let mut bus = st.bus.subscribe();
    st.app.set_char_pref("ann", "char_1");
    let del = send(&st, empty("DELETE", "/admin/users/ann", Some(&root))).await;
    assert_eq!(del.status, StatusCode::OK);
    assert_eq!(bus.try_recv().unwrap(), ControlEvent::Kick { user_id: "ann".into() });
    assert!(st.app.char_pref("ann").is_none(), "the cascade took the prefs");
    assert!(st.auth.session_user(&ann).is_none());
    // Zone grants go through can(): an owner may grant, a stranger may not.
    let owner = user(&st, "own", false);
    let z = st.zones.create("Owned", 10, 10, Some("own")).unwrap();
    let grant = send(
        &st,
        json_req(
            "POST",
            &format!("/admin/zone/{z}/admins"),
            Some(&owner),
            json!({"userId": "root"}),
        ),
    )
    .await;
    assert_eq!(grant.status, StatusCode::OK);
    let stranger = user(&st, "str", false);
    let no = send(
        &st,
        json_req(
            "POST",
            &format!("/admin/zone/{z}/admins"),
            Some(&stranger),
            json!({"userId": "str"}),
        ),
    )
    .await;
    assert_eq!(no.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn admin_oidc_settings_split_and_validation() {
    let st = state_with(|c| {
        c.oidc_env = Some(crate::oidc::OidcEnv {
            issuer: "https://auth.example".into(),
            client_id: "env-client".into(),
            client_secret: Some("SECRET".into()),
            redirect_uri: "https://w.example/auth/oauth/callback".into(),
            scopes: "openid profile".into(),
            label: "Zitadel".into(),
            admin_role: None,
            roles_claim: "urn:zitadel:iam:org:project:roles".into(),
            claim_existing: true,
            end_session: false,
        })
    });
    let root = user(&st, "root", true);
    let got = send(&st, empty("GET", "/admin/oidc", Some(&root))).await;
    assert_eq!(got.json()["secret"]["active"], true);
    assert!(!got.text().contains("SECRET"), "the secret never leaves the server");
    let bad = send(
        &st,
        json_req(
            "PUT",
            "/admin/oidc",
            Some(&root),
            json!({"issuer": "http://evil.example"}),
        ),
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.json()["field"], "issuer");
    let half = send(
        &st,
        json_req(
            "PUT",
            "/admin/oidc",
            Some(&root),
            json!({"clientId": "new", "redirectUri": "https://w/elsewhere"}),
        ),
    )
    .await;
    assert_eq!(half.status, StatusCode::BAD_REQUEST);
    assert!(
        crate::oidc::settings::connection_override(&st.app).client_id.is_empty(),
        "a refusal refuses the whole patch"
    );
    let moved = send(
        &st,
        json_req(
            "PUT",
            "/admin/oidc",
            Some(&root),
            json!({"issuer": "https://other.example/"}),
        ),
    )
    .await;
    assert_eq!(moved.status, StatusCode::OK);
    assert_eq!(
        moved.json()["secretActive"],
        false,
        "an overridden issuer withholds the secret"
    );
    assert_eq!(crate::oidc::oidc_config(&st).unwrap().issuer, "https://other.example");
    let scopes = send(
        &st,
        json_req(
            "PUT",
            "/admin/oidc",
            Some(&root),
            json!({"issuer": "", "scopes": "profile  profile email"}),
        ),
    )
    .await;
    assert_eq!(scopes.json()["secretActive"], true);
    assert_eq!(crate::oidc::oidc_config(&st).unwrap().scopes, "openid profile email");
}

#[tokio::test]
async fn arcade_and_suggestions() {
    let st = state();
    assert_eq!(
        send(&st, empty("GET", "/arcade/catalog", None)).await.status,
        StatusCode::OK
    );
    assert_eq!(
        send(&st, empty("GET", "/mumble/config", None)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let sid = user(&st, "ann", false);
    let m = send(&st, empty("GET", "/mumble/config", Some(&sid))).await;
    assert_eq!(m.json()["port"], 64738);
}

#[tokio::test]
async fn feed_refuses_without_an_agent_token() {
    let st = state();
    // Without the WebSocket handshake headers axum refuses before auth; with a bad token the
    // socket would close 4001. What must hold here: no route answers a plain GET with data.
    let r = send(&st, Request::builder().uri("/feed").body(Body::empty()).unwrap()).await;
    assert_ne!(r.status, StatusCode::OK);
    let v: Value = r.json();
    assert!(v.get("token").is_none());
}

/// Port of `feedSocketErrors.int.test.ts` (e08eeec9): a frame over the feed's cap, with and without
/// an accepted connection, closes that socket and nothing else — the server keeps answering and a
/// valid feeder can still connect afterwards.
#[tokio::test]
async fn feed_survives_an_oversized_frame() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message as WsMsg;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

    let st = state();
    user(&st, "ann", false);
    let token = st.users.get("ann").unwrap().agent_token;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = crate::router(st.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await });

    let b64 = |s: &str| {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s)
    };
    let connect = |tok: Option<String>| {
        let mut req = format!("ws://{addr}/feed").into_client_request().unwrap();
        let protos = match tok {
            Some(t) => format!("pa1, u.{}, t.{}", b64("ann"), b64(&t)),
            None => "pa1".to_owned(),
        };
        req.headers_mut()
            .insert("sec-websocket-protocol", protos.parse().unwrap());
        let cfg = WebSocketConfig::default().max_message_size(None).max_frame_size(None);
        tokio_tungstenite::connect_async_with_config(req, Some(cfg), false)
    };
    let oversized = "x".repeat((16 << 20) + 1);

    for tok in [Some(token.clone()), None] {
        let (mut ws, _) = connect(tok).await.expect("handshake");
        let _ = ws.send(WsMsg::text(oversized.clone())).await;
        // The server closes (or resets) this socket; draining must end, not hang.
        let drained = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while let Some(Ok(_)) = ws.next().await {}
        })
        .await;
        assert!(drained.is_ok(), "socket was not closed after an oversized frame");
    }

    // Still serving: a plain request answers, and a valid feeder connects and is kept open.
    assert!(!server.is_finished());
    let (mut ws, _) = connect(Some(token)).await.expect("handshake after the bad frames");
    ws.send(WsMsg::text(r#"{"s":"k","ls":[]}"#)).await.unwrap();
    let open = tokio::time::timeout(std::time::Duration::from_millis(300), ws.next()).await;
    assert!(open.is_err(), "a valid feeder was closed: {open:?}");
    server.abort();
}

/// The `expires` column of a session row, or `None` once it is gone.
fn session_expires(st: &crate::ApiState, sid: &str) -> Option<i64> {
    use rusqlite::OptionalExtension;
    st.auth
        .db()
        .lock()
        .query_row("SELECT expires FROM sessions WHERE sid = ?1", [sid], |r| r.get(0))
        .optional()
        .unwrap()
}

fn set_session_expires(st: &crate::ApiState, sid: &str, at: i64) {
    st.auth
        .db()
        .lock()
        .execute("UPDATE sessions SET expires = ?1 WHERE sid = ?2", rusqlite::params![at, sid])
        .unwrap();
}

#[tokio::test]
async fn a_used_session_slides_and_an_unused_one_still_expires() {
    use crate::auth::SESSION_TTL_MS;
    use crate::db::now_ms;
    const DAY: i64 = 24 * 60 * 60 * 1000;
    let st = state();
    let sid = user(&st, "ann", false);

    // More than half its life left: used, but not rewritten (no write per request).
    let marker = now_ms() + SESSION_TTL_MS - 1000;
    set_session_expires(&st, &sid, marker);
    assert!(st.auth.session_user(&sid).is_some());
    assert_eq!(session_expires(&st, &sid), Some(marker));

    // Six days after sign-in: used, so pushed out to a full TTL again.
    set_session_expires(&st, &sid, now_ms() + DAY);
    let t0 = now_ms();
    assert!(st.auth.session_user(&sid).is_some());
    assert!(session_expires(&st, &sid).unwrap() >= t0 + SESSION_TTL_MS);

    // The other store's lookup is the same rule (one function, `auth::live_session`).
    set_session_expires(&st, &sid, now_ms() + DAY);
    assert_eq!(st.app.session_user_id(&sid).as_deref(), Some("ann"));
    assert!(session_expires(&st, &sid).unwrap() > now_ms() + SESSION_TTL_MS - 60_000);

    // Not used in time: gone, and use cannot revive it.
    set_session_expires(&st, &sid, now_ms() - 1);
    assert!(st.auth.session_user(&sid).is_none());
    assert_eq!(session_expires(&st, &sid), None);
}

#[tokio::test]
async fn a_signed_in_navigation_re_sends_the_cookie_and_nothing_else_does() {
    let st = state();
    let sid = user(&st, "ann", false);
    let set_cookie = |r: &Res| {
        r.headers
            .get_all(axum::http::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok().map(str::to_owned))
            .find(|c| c.starts_with("pixel_stream_sid="))
    };

    // Any route behind `require_session` (the page `/` is one, in pa-server); the gate decides.
    const GATED: &str = "/art/character/char_0";
    let nav = send(
        &st,
        req("GET", GATED, Some(&sid))
            .header("accept", "text/html")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let c = set_cookie(&nav).expect("a page load re-sends the cookie");
    assert!(c.starts_with(&format!("pixel_stream_sid={sid};")), "the same session: {c}");
    assert!(c.contains(&format!("Max-Age={}", crate::auth::COOKIE_MAX_AGE_SECS)), "{c}");
    assert!(crate::auth::COOKIE_MAX_AGE_SECS * 1000 > crate::auth::SESSION_TTL_MS, "the row decides");

    let api = send(&st, empty("GET", GATED, Some(&sid))).await;
    assert_ne!(api.status, StatusCode::UNAUTHORIZED);
    assert_eq!(set_cookie(&api), None, "no Set-Cookie on a programmatic fetch");

    let bearer = send(
        &st,
        req("GET", GATED, None)
            .header("authorization", format!("Bearer {sid}"))
            .header("accept", "text/html")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(set_cookie(&bearer), None, "a bearer never becomes a browser cookie");
}
