//! Ports of `oidcLogin.int.test.ts`, `oidcAccountLink.int.test.ts` and `oidcRuntimeConfig`,
//! against a fake provider on loopback.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use super::*;
use crate::testing::*;

/// A provider whose userinfo answers whatever the test put in `profile`.
async fn provider(profile: Arc<Mutex<Value>>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let b = base.clone();
    let p = profile.clone();
    let app = Router::new()
        .route(
            "/.well-known/openid-configuration",
            get(move || {
                let b = b.clone();
                async move {
                    Json(json!({
                        "authorization_endpoint": format!("{b}/authorize"),
                        "token_endpoint": format!("{b}/token"),
                        "userinfo_endpoint": format!("{b}/userinfo"),
                    }))
                }
            }),
        )
        .route(
            "/token",
            post(|| async { Json(json!({ "access_token": "at", "id_token": null })) }),
        )
        .route(
            "/userinfo",
            get(move || {
                let p = p.clone();
                async move { Json(p.lock().unwrap().clone()) }
            }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

fn env(issuer: &str, admin_role: Option<&str>) -> OidcEnv {
    OidcEnv {
        issuer: issuer.into(),
        client_id: "c".into(),
        client_secret: None,
        redirect_uri: "http://localhost/auth/oauth/callback".into(),
        scopes: "openid".into(),
        label: "Zitadel".into(),
        admin_role: admin_role.map(str::to_owned),
        roles_claim: "urn:zitadel:iam:org:project:roles".into(),
        claim_existing: true,
        end_session: false,
    }
}

fn cookie_value(res: &Res, name: &str) -> Option<String> {
    res.headers.get_all("set-cookie").iter().find_map(|v| {
        let s = v.to_str().ok()?;
        let kv = s.split(';').next()?;
        let (k, v) = kv.split_once('=')?;
        (k == name && !v.is_empty()).then(|| v.to_owned())
    })
}

async fn browser_login(st: &Arc<crate::ApiState>, with_cookie: bool) -> Res {
    let start = send(st, empty("GET", "/auth/oauth/start", None)).await;
    assert_eq!(
        start.status,
        StatusCode::SEE_OTHER.max(start.status),
        "{}",
        start.text()
    );
    let state = cookie_value(&start, "pixel_oauth_state").expect("state cookie");
    let location = start.headers["location"].to_str().unwrap();
    assert!(location.contains("code_challenge_method=S256"));
    let mut r = req("GET", &format!("/auth/oauth/callback?state={state}&code=abc"), None);
    if with_cookie {
        r = r.header("cookie", format!("pixel_oauth_state={state}"));
    }
    send(st, r.body(Body::empty()).unwrap()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn login_provisions_by_subject_and_maps_roles_but_not_the_last_admin() {
    let profile = Arc::new(Mutex::new(json!({
        "sub": "S1", "preferred_username": "Ann@corp", "name": "Ann A",
        "urn:zitadel:iam:org:project:123:roles": { "admin": {} },
    })));
    let issuer = provider(profile.clone()).await;
    let st = state_with(|c| c.oidc_env = Some(env(&issuer, Some("admin"))));
    let r = browser_login(&st, true).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.text());
    let sid = cookie_value(&r, "pixel_stream_sid").expect("a session");
    let u = st.auth.session_user(&sid).unwrap();
    assert_eq!(u.user_id, "ann");
    assert!(u.is_admin, "role from the URN-shaped claim");
    assert!(
        !st.users.get("ann").unwrap().has_password,
        "a provisioned account has no password"
    );
    // A rename in the directory keeps the account: the subject is the identity.
    *profile.lock().unwrap() = json!({"sub": "S1", "preferred_username": "annette", "name": "Annette"});
    let r = browser_login(&st, true).await;
    let u = st
        .auth
        .session_user(&cookie_value(&r, "pixel_stream_sid").unwrap())
        .unwrap();
    assert_eq!(u.user_id, "ann");
    assert_eq!(u.display_name, "Annette");
    assert!(u.is_admin, "the last usable admin is not revoked");
    // A different subject with a colliding name gets a suffix, never the same account.
    *profile.lock().unwrap() = json!({"sub": "S2", "preferred_username": "ann"});
    let r = browser_login(&st, true).await;
    let u = st
        .auth
        .session_user(&cookie_value(&r, "pixel_stream_sid").unwrap())
        .unwrap();
    assert_eq!(u.user_id, "ann-2");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_callback_needs_the_state_cookie_and_a_disabled_account_stays_out() {
    let profile = Arc::new(Mutex::new(json!({"sub": "S1", "preferred_username": "bob"})));
    let issuer = provider(profile).await;
    let st = state_with(|c| c.oidc_env = Some(env(&issuer, None)));
    let r = browser_login(&st, false).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "login CSRF: no cookie, no login");
    assert!(cookie_value(&r, "pixel_stream_sid").is_none());
    let r = browser_login(&st, true).await;
    assert!(cookie_value(&r, "pixel_stream_sid").is_some());
    st.users.set_disabled("bob", true);
    let r = browser_login(&st, true).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn linking_ends_in_a_confirmation_and_refuses_the_dangerous_cases() {
    let profile = Arc::new(Mutex::new(json!({"sub": "S9", "preferred_username": "dir-ann"})));
    let issuer = provider(profile).await;
    let st = state_with(|c| c.oidc_env = Some(env(&issuer, None)));
    let sid = user(&st, "ann", false);
    let start = send(&st, json_req("POST", "/auth/oauth/link/start", Some(&sid), json!({}))).await;
    assert_eq!(start.status, StatusCode::OK, "{}", start.text());
    let auth_url = start.json()["authUrl"].as_str().unwrap().to_owned();
    let device = start.json()["deviceCode"].as_str().unwrap().to_owned();
    let state = url::Url::parse(&auth_url)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "state")
        .unwrap()
        .1
        .into_owned();
    // A pairing flow needs no cookie (the system browser has none).
    let cb = send(
        &st,
        empty("GET", &format!("/auth/oauth/callback?state={state}&code=x"), None),
    )
    .await;
    assert_eq!(cb.status, StatusCode::OK);
    let page = cb.text();
    assert!(
        page.contains("dir-ann") && page.contains("ann"),
        "names both identities"
    );
    assert!(
        provision::link_for(&st.db, "ann").is_none(),
        "nothing written before the yes"
    );
    let token = page
        .split("name=\"token\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    let poll = send(
        &st,
        json_req(
            "POST",
            "/auth/oauth/link/poll",
            Some(&sid),
            json!({"deviceCode": device}),
        ),
    )
    .await;
    assert_eq!(poll.status, StatusCode::ACCEPTED);
    let confirm = send(
        &st,
        req("POST", "/auth/oauth/link/confirm", None)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(format!("token={token}")))
            .unwrap(),
    )
    .await;
    assert_eq!(confirm.status, StatusCode::OK);
    assert!(provision::link_for(&st.db, "ann").is_some());
    let poll = send(
        &st,
        json_req(
            "POST",
            "/auth/oauth/link/poll",
            Some(&sid),
            json!({"deviceCode": device}),
        ),
    )
    .await;
    assert_eq!(poll.json()["status"], "linked");
    // One-shot.
    let again = send(
        &st,
        req("POST", "/auth/oauth/link/confirm", None)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(format!("token={token}")))
            .unwrap(),
    )
    .await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);
    // The subject is taken: another account cannot claim it.
    let bob = user(&st, "bob", false);
    let _ = bob;
    assert!(provision::link_account(&st.db, "bob", "S9", "Zitadel").is_err());
    // Disconnecting the only way in is refused (a provisioned account has no password).
    st.users
        .create_provisioned_user("prov", crate::user_store::Role::User, None)
        .unwrap();
    provision::link(&st.db, "S10", "prov");
    assert!(provision::unlink_account(&st.db, "prov", "Zitadel").is_err());
    assert!(provision::unlink_account(&st.db, "ann", "Zitadel").is_ok());
}

#[test]
fn readclaims_reads_roles_from_both_places_and_nothing_else() {
    let cfg = OidcConfig {
        issuer: "https://i".into(),
        client_id: "c".into(),
        client_secret: None,
        redirect_uri: "https://r/auth/oauth/callback".into(),
        scopes: "openid".into(),
        label: "Z".into(),
        admin_role: Some("admin".into()),
        roles_claim: "custom_roles".into(),
        claim_existing: true,
        end_session: false,
    };
    let c = provision::read_claims(
        &json!({"sub": "s", "custom_roles": ["a"], "groups": ["admin"], "roles": ["admin"]}),
        &cfg,
        Some(&json!({"urn:zitadel:iam:org:project:roles": {"b": {}}})),
    )
    .unwrap();
    assert_eq!(c.roles, vec!["a", "b"]);
    assert!(provision::read_claims(&json!({}), &cfg, None).is_err());
}

#[test]
fn settings_validation() {
    use settings::*;
    assert!(issuer_error("https://auth.example/realms/x").is_none());
    assert!(issuer_error("http://auth.example").is_some());
    assert!(issuer_error("http://localhost:8080").is_none());
    assert!(issuer_error("https://a?x=1").is_some());
    assert!(redirect_uri_error("https://w/auth/oauth/callback").is_none());
    assert!(redirect_uri_error("https://w/other").is_some());
    assert!(scopes_error("openid \"x").is_some());
    assert!(client_id_error("a b").is_some());
    assert_eq!(clean_label("  Sign\u{7}  in "), "Sign in");
}
