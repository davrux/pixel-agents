//! The same calls against a real isolated server (`MOCK=8`), opt-in: set `PA_ADMIN_LIVE_URL` to its
//! origin (for example `http://127.0.0.1:2722`) and `PA_ADMIN_LIVE_TOKEN` to its admin token. Without
//! them every test here returns at once, so the suite never depends on a server being up.
//!
//! The overlay's state machine is driven with the real pa-net admin client: the bearer, the JSON
//! bodies and the server's own answers are the ones the Electron client would meet.

use std::sync::Arc;

use pa_admin::{AdminCall, AdminState, Body, Intent, Tab, run_call};
use pa_net::auth::{self, SignInResult};
use pa_net::tls::{TrustStore, tofu_client_config};
use pa_net::{FixedToken, Http, Origin};

fn live() -> Option<(String, String)> {
    let url = std::env::var("PA_ADMIN_LIVE_URL").ok()?;
    let tok = std::env::var("PA_ADMIN_LIVE_TOKEN").unwrap_or_else(|_| "nativetest12".into());
    Some((url, tok))
}

fn client(url: &str, token: Option<String>) -> Http {
    Http::new(
        Origin::parse(url).expect("origin"),
        tofu_client_config(&TrustStore::default()),
        Arc::new(FixedToken(token)),
    )
}

async fn bearer(url: &str, admin_token: &str, login: &str) -> String {
    let http = client(url, None);
    match auth::register(&http, login, "padmin-pw12345", admin_token)
        .await
        .expect("register")
    {
        SignInResult::Token(t) => t,
        other => panic!("no token: {other:?}"),
    }
}

/// Runs every queued admin call against the server, feeding the answers back, until quiet.
async fn settle(st: &mut AdminState, http: &Http, mut queue: Vec<Intent>) -> Vec<(String, u16)> {
    let mut log = Vec::new();
    let mut guard = 0;
    while !queue.is_empty() && guard < 50 {
        guard += 1;
        let batch = std::mem::take(&mut queue);
        for i in batch {
            if let Intent::Admin(c) = i {
                let c: AdminCall = c;
                let (id, r) = run_call(http, &c).await;
                log.push((format!("{} {}", c.method, c.path), r.status));
                queue.extend(st.on_reply(id, r));
            }
        }
    }
    log
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_admin_tabs_and_actions() {
    let Some((url, admin_token)) = live() else {
        return;
    };
    let token = bearer(&url, &admin_token, "livepadmin").await;
    let http = client(&url, Some(token));
    let mut st = AdminState::new(&url);

    // Open: whoami + users.
    let q = st.start();
    let log = settle(&mut st, &http, q).await;
    assert_eq!(log[0], ("GET /admin/whoami".to_owned(), 200));
    assert_eq!(log[1], ("GET /admin/users".to_owned(), 200));
    assert_eq!(st.body, Body::Ready);
    assert_eq!(st.me.as_ref().map(|m| m.0.as_str()), Some("livepadmin"));
    assert!(
        st.users
            .iter()
            .any(|u| u.user_id == "livepadmin" && u.is_admin())
    );

    // Create, change role, disable, enable, reset 2FA is not offered (no totp), delete.
    st.create = ("  Liveuser  ".into(), "livepw-12345".into(), 0);
    let q = st.create_user();
    settle(&mut st, &http, q).await;
    assert_eq!(st.toast.as_ref().unwrap().text, "Created \"liveuser\".");
    assert!(st.users.iter().any(|u| u.user_id == "liveuser"));
    let q = st.set_role("liveuser", "admin");
    settle(&mut st, &http, q).await;
    assert_eq!(
        st.toast.as_ref().unwrap().text,
        "\"liveuser\" is now Admin."
    );
    let u = st
        .users
        .iter()
        .find(|u| u.user_id == "liveuser")
        .unwrap()
        .clone();
    assert!(u.is_admin());
    let q = st.set_role("liveuser", "user");
    settle(&mut st, &http, q).await;
    // A duplicate create shows the mapped text.
    st.create = ("liveuser".into(), "livepw-12345".into(), 0);
    let q = st.create_user();
    settle(&mut st, &http, q).await;
    assert_eq!(
        st.toast.as_ref().unwrap().text,
        "Create: a user with that login id already exists"
    );
    // Weak password: the server's 400, mapped.
    st.create = ("liveweak".into(), "abc".into(), 0);
    let q = st.create_user();
    settle(&mut st, &http, q).await;
    assert_eq!(
        st.toast.as_ref().unwrap().text,
        "Create: password too short (min 6 characters)"
    );
    // Deleting the own account is refused.
    let me = st.me.clone().unwrap().0;
    let c = pa_admin_delete(&http, &me).await;
    assert_eq!(c.0, 409);
    assert_eq!(c.1, "cannot delete yourself");
    let c = pa_admin_delete(&http, "liveuser").await;
    assert_eq!(c.0, 200);

    // Zones: list, open the first, privacy, owner, password, members, cabinets.
    let q = st.select_tab(Tab::Zones);
    let log = settle(&mut st, &http, q).await;
    assert!(log.iter().all(|(_, s)| *s == 200), "{log:?}");
    assert!(!st.zones.is_empty());
    let zone = st.zones[0].clone();
    let q = st.toggle_zone(&zone.id);
    let log = settle(&mut st, &http, q).await;
    assert!(log.iter().all(|(_, s)| *s == 200), "{log:?}");
    let q = st.toggle_private(&zone);
    settle(&mut st, &http, q).await;
    assert!(
        st.toast
            .as_ref()
            .unwrap()
            .text
            .starts_with(&format!("{} is now ", zone.label))
    );
    let z2 = st.zone(&zone.id).unwrap().clone();
    assert_ne!(
        z2.private, zone.private,
        "the refreshed row shows the new privacy"
    );
    let q = st.toggle_private(&z2);
    settle(&mut st, &http, q).await;
    let zc = st.zone(&zone.id).unwrap().clone();
    let q = st.take_ownership(&zc);
    settle(&mut st, &http, q).await;
    assert_eq!(
        st.toast.as_ref().unwrap().text,
        format!("You now own {}.", zone.label)
    );
    assert_eq!(
        st.zone(&zone.id).unwrap().owner_id.as_deref(),
        Some("livepadmin")
    );
    let z3 = st.zone(&zone.id).unwrap().clone();
    let q = st.clear_owner(&z3);
    settle(&mut st, &http, q).await;
    assert_eq!(st.zone(&zone.id).unwrap().owner_id, None);

    // Meetings, arcade, quotes, sign-in all answer.
    for tab in [Tab::Meetings, Tab::Arcade, Tab::Quotes, Tab::SignIn] {
        let q = st.select_tab(tab);
        let log = settle(&mut st, &http, q).await;
        assert!(log.iter().all(|(_, s)| *s == 200), "{tab:?}: {log:?}");
        assert_eq!(st.body, Body::Ready, "{tab:?}");
    }
    assert!(st.oidc.is_some());
    assert!(st.quotes.is_some());
    // Quotes: save an edit, then put it back.
    let original = st.quotes.as_ref().unwrap().saved.clone();
    st.quotes.as_mut().unwrap().text = format!("{original}\nA live quote.");
    st.quotes.as_mut().unwrap().relint();
    assert!(st.quotes.as_ref().unwrap().can_save());
    let q = st.save_quotes();
    settle(&mut st, &http, q).await;
    assert!(
        st.toast
            .as_ref()
            .unwrap()
            .text
            .starts_with("Quotes saved (")
    );
    st.quotes.as_mut().unwrap().text = original.clone();
    st.quotes.as_mut().unwrap().relint();
    let q = st.save_quotes();
    settle(&mut st, &http, q).await;
    assert_eq!(
        st.quotes.as_ref().unwrap().saved,
        original.replace("\r\n", "\n")
    );
    // A line the server refuses: the lint already blocks it, but the server answers with its list.
    st.quotes.as_mut().unwrap().text = "ok\nok".into();
    let q = st.save_quotes();
    settle(&mut st, &http, q).await;
    assert_eq!(
        st.toast.as_ref().unwrap().text.split(':').next(),
        Some("Save quotes")
    );
    assert!(!st.quotes.as_ref().unwrap().problems().is_empty());
}

/// The delete call of the overlay (a dialog is UI-only), run through the same client.
async fn pa_admin_delete(http: &Http, id: &str) -> (u16, String) {
    let (_, r) = run_call(
        http,
        &pa_admin::AdminCall {
            id: 0,
            method: "DELETE",
            path: format!("/admin/users/{id}"),
            body: None,
        },
    )
    .await;
    (r.status, r.error.unwrap_or_default())
}
