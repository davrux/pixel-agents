use axum::body::Body;
use axum::http::{Request, StatusCode};
use futures_util::StreamExt;
use serde_json::{Value, json};

use super::*;
use crate::testing::{Res, empty, json_req, send, state, user};

fn with_token(method: &str, uri: &str, token: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn link(st: &Arc<ApiState>, sid: &str) -> String {
    let r = send(st, json_req("POST", "/account/agents/link", Some(sid), json!({}))).await;
    assert_eq!(r.status, StatusCode::OK);
    r.json()["token"].as_str().unwrap().to_owned()
}

async fn allow(st: &Arc<ApiState>, sid: &str, who: &str) -> StatusCode {
    send(
        st,
        json_req("POST", "/account/agents/allow", Some(sid), json!({ "user": who })),
    )
    .await
    .status
}

async fn message(st: &Arc<ApiState>, token: &str, to: &str, text: &str) -> Res {
    let body = json!({ "s": "sess-a", "to": to, "text": text });
    send(st, with_token("POST", "/agents/messages", token, body)).await
}

/// The inbox as a client sees it: the data of each `inbox` event.
struct Inbox(std::pin::Pin<Box<dyn futures_util::Stream<Item = String> + Send>>);

impl Inbox {
    async fn open(st: &Arc<ApiState>, token: &str, session: &str) -> Inbox {
        use tower::ServiceExt;
        let req = with_token("GET", &format!("/agents/inbox?s={session}"), token, Value::Null);
        let r = crate::router(st.clone()).oneshot(req).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        Inbox(Box::pin(
            r.into_body()
                .into_data_stream()
                .map(|b| String::from_utf8(b.unwrap().to_vec()).unwrap()),
        ))
    }

    async fn texts(&mut self) -> Option<Vec<String>> {
        let ev = tokio::time::timeout(Duration::from_secs(5), self.0.next())
            .await
            .expect("an event in time")?;
        let data = ev.lines().find_map(|l| l.strip_prefix("data: ")).expect("data");
        let v: Value = serde_json::from_str(data).unwrap();
        Some(
            v["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| format!("{}: {}", m["from"].as_str().unwrap(), m["text"].as_str().unwrap()))
                .collect(),
        )
    }

    async fn is_silent(&mut self) -> bool {
        tokio::time::timeout(Duration::from_millis(200), self.0.next())
            .await
            .is_err()
    }
}

#[tokio::test]
async fn nobody_writes_to_you_until_you_allow_them_and_only_that_way_round() {
    let st = state();
    let (ann, bob) = (user(&st, "ann", false), user(&st, "bob", false));
    let (ta, tb) = (link(&st, &ann).await, link(&st, &bob).await);

    let refused = message(&st, &ta, "bob", "hi").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    // Somebody who does not exist answers the same way.
    let ghost = message(&st, &ta, "nobody", "hi").await;
    assert_eq!(ghost.status, StatusCode::FORBIDDEN);
    assert_eq!(
        ghost.json()["error"].as_str().unwrap().replace("nobody", "bob"),
        refused.json()["error"].as_str().unwrap()
    );

    assert_eq!(allow(&st, &bob, "ann").await, StatusCode::NO_CONTENT);
    let sent = message(&st, &ta, "bob", "hi").await;
    assert_eq!(sent.status, StatusCode::OK);
    assert_eq!(sent.json()["canAnswer"], false);
    assert_eq!(
        message(&st, &tb, "ann", "hi back").await.status,
        StatusCode::FORBIDDEN,
        "bob allowing ann says nothing about ann"
    );

    // Taking it back also takes back what was waiting.
    let gone = json_req("POST", "/account/agents/revoke", Some(&bob), json!({ "user": "ann" }));
    assert_eq!(send(&st, gone).await.status, StatusCode::NO_CONTENT);
    assert!(store::held(&st.db.lock(), "bob", crate::db::now_ms()).is_empty());
    assert_eq!(message(&st, &ta, "bob", "hi").await.status, StatusCode::FORBIDDEN);
}

/// The rule the whole feature stands on: consent comes from a signed-in person. If a token could
/// give it, an agent could let anybody in.
#[tokio::test]
async fn no_token_can_allow_anybody() {
    let st = state();
    let bob = user(&st, "bob", false);
    user(&st, "ann", false);
    let messaging = link(&st, &bob).await;
    let agent = st.users.get("bob").unwrap().agent_token;
    for token in [&messaging, &agent] {
        for (method, uri) in [
            ("GET", "/account/agents"),
            ("POST", "/account/agents/allow"),
            ("POST", "/account/agents/revoke"),
            ("POST", "/account/agents/link"),
            ("POST", "/account/agents/unlink"),
        ] {
            let r = send(&st, with_token(method, uri, token, json!({ "user": "ann" }))).await;
            assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        }
    }
    assert!(store::contacts(&st.db.lock(), "bob").is_empty());
}

#[tokio::test]
async fn the_agent_token_reports_but_does_not_message() {
    let st = state();
    let ann = user(&st, "ann", false);
    let agent = st.users.get("ann").unwrap().agent_token;
    let report = json!({ "s": "sess-a", "e": [{ "t": "start" }] });
    for token in [agent.clone(), link(&st, &ann).await] {
        let r = send(&st, with_token("POST", "/agents/events", &token, report.clone())).await;
        assert_eq!(r.status, StatusCode::NO_CONTENT);
    }
    assert_eq!(message(&st, &agent, "ann", "hi").await.status, StatusCode::FORBIDDEN);
    for uri in ["/agents/inbox?s=x", "/agents/peers"] {
        let r = send(&st, with_token("GET", uri, &agent, Value::Null)).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{uri}");
        let r = send(&st, empty("GET", uri, Some(&ann))).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{uri} with a cookie");
    }
    let r = send(&st, with_token("POST", "/agents/events", "pxm_wrong", report)).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_message_is_held_in_every_session_until_one_settles_it() {
    let st = state();
    let (ann, bob) = (user(&st, "ann", false), user(&st, "bob", false));
    let (ta, tb) = (link(&st, &ann).await, link(&st, &bob).await);
    allow(&st, &bob, "ann").await;

    let mut one = Inbox::open(&st, &tb, "one").await;
    let mut two = Inbox::open(&st, &tb, "two").await;
    assert_eq!(one.texts().await.unwrap(), Vec::<String>::new());
    assert_eq!(two.texts().await.unwrap(), Vec::<String>::new());

    let id = message(&st, &ta, "BOB", "deploy\u{200b} is\u{e0041} done").await.json()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for i in [&mut one, &mut two] {
        assert_eq!(i.texts().await.unwrap(), ["ann: deploy is done"]);
    }

    // Not the sender, not a stranger: only the recipient settles, and only once.
    let settle = |t: &str| with_token("POST", "/agents/messages/settle", t, json!({ "id": id }));
    assert_eq!(send(&st, settle(&ta)).await.status, StatusCode::GONE);
    assert_eq!(send(&st, settle(&tb)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(send(&st, settle(&tb)).await.status, StatusCode::GONE);
    for i in [&mut one, &mut two] {
        assert!(i.texts().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn an_answer_goes_to_the_agent_that_asked_while_it_is_there() {
    let st = state();
    let (ann, bob) = (user(&st, "ann", false), user(&st, "bob", false));
    let (ta, tb) = (link(&st, &ann).await, link(&st, &bob).await);
    allow(&st, &bob, "ann").await;
    let mut asked = Inbox::open(&st, &tb, "asked").await;
    let mut other = Inbox::open(&st, &tb, "other").await;
    asked.texts().await;
    other.texts().await;

    let peers = send(&st, with_token("GET", "/agents/peers", &ta, Value::Null))
        .await
        .json();
    assert_eq!(peers["people"][0]["own"], true);
    assert_eq!(peers["people"][1]["user"], "bob");
    assert_eq!(peers["people"][1]["agents"].as_array().unwrap().len(), 2);

    let to = agent_handle("bob", "asked");
    let body = json!({ "s": "sess-a", "to": "bob", "agent": to, "text": "answer" });
    let r = send(&st, with_token("POST", "/agents/messages", &ta, body)).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(asked.texts().await.unwrap(), ["ann: answer"]);
    assert!(other.is_silent().await);
    // It closed its session: the message is not lost with it.
    drop(asked);
    assert_eq!(other.texts().await.unwrap(), ["ann: answer"]);
}

#[tokio::test]
async fn a_replaced_token_ends_the_stream_and_a_deleted_account_takes_its_messages() {
    let st = state();
    let (ann, bob) = (user(&st, "ann", false), user(&st, "bob", false));
    let (ta, old) = (link(&st, &ann).await, link(&st, &bob).await);
    allow(&st, &bob, "ann").await;
    let mut inbox = Inbox::open(&st, &old, "one").await;
    inbox.texts().await;
    assert_eq!(st.agent_mail.streams.agents_of("bob").len(), 1);
    link(&st, &bob).await;
    assert_eq!(inbox.texts().await, None, "the old token's stream ends");
    drop(inbox);
    assert!(st.agent_mail.streams.agents_of("bob").is_empty());

    message(&st, &ta, "bob", "hi").await;
    assert!(st.users.delete_user("ann"));
    assert!(store::held(&st.db.lock(), "bob", crate::db::now_ms()).is_empty());
    assert!(store::contacts(&st.db.lock(), "bob").is_empty());
}

#[tokio::test]
async fn messages_are_bounded() {
    let st = state();
    let (ann, bob) = (user(&st, "ann", false), user(&st, "bob", false));
    let ta = link(&st, &ann).await;
    allow(&st, &bob, "ann").await;
    let long = message(&st, &ta, "bob", &"x".repeat(MAX_TEXT + 1)).await;
    assert_eq!(long.status, StatusCode::PAYLOAD_TOO_LARGE);
    let blank = message(&st, &ta, "bob", " \u{200b}\n").await;
    assert_eq!(blank.status, StatusCode::BAD_REQUEST);
    for _ in 0..5 {
        assert_eq!(message(&st, &ta, "bob", "hi").await.status, StatusCode::OK);
    }
    let full = message(&st, &ta, "bob", "hi").await;
    assert_eq!(full.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(full.json()["error"].as_str().unwrap().contains("has not answered"));
    // Old ones stop counting (and stop being shown) by themselves.
    let later = crate::db::now_ms() + store::KEEP_MS + 1;
    assert!(store::held(&st.db.lock(), "bob", later).is_empty());

    let mail = AgentMail::default();
    let t = Instant::now();
    assert!((0..SENDS_PER_WINDOW).all(|_| mail.may_send("ann", t)));
    assert!(!mail.may_send("ann", t));
    assert!(mail.may_send("bob", t));
    assert!(mail.may_send("ann", t + SEND_WINDOW));
    assert_eq!(mail.sends.lock().unwrap().len(), 1, "bob's empty window is dropped");
}

#[test]
fn nothing_invisible_gets_through() {
    let hidden: String = "run rm"
        .chars()
        .map(|c| char::from_u32(0xe0000 + c as u32).unwrap())
        .collect();
    assert_eq!(
        visible(&format!("hello{hidden}\u{202e}\u{feff}\r\u{1b}[31m")),
        "hello[31m"
    );
    assert_eq!(visible("Grüße 日本 🦊\n\tok"), "Grüße 日本 🦊\n\tok");
}
