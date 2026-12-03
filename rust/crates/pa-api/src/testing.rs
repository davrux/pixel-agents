//! Route-test helpers: a fresh state in a temp directory and `oneshot` requests.

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

use crate::{ApiConfig, ApiState};

pub fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

pub fn state_with(f: impl FnOnce(&mut ApiConfig)) -> Arc<ApiState> {
    let dir = std::env::temp_dir().join(format!("pa-api-state-{}-{}", std::process::id(), rand::random::<u64>()));
    let mut cfg = ApiConfig::bare(dir, repo());
    f(&mut cfg);
    ApiState::open(cfg).expect("open state")
}

pub fn state() -> Arc<ApiState> {
    state_with(|_| {})
}

/// An account with a password, and a session for it.
pub fn user(st: &ApiState, id: &str, admin: bool) -> String {
    let role = if admin {
        crate::user_store::Role::Admin
    } else {
        crate::user_store::Role::User
    };
    st.users.create_user(id, "password1", role).expect("create user");
    st.auth.create_session(id).expect("session")
}

pub struct Res {
    pub status: StatusCode,
    pub headers: axum::http::HeaderMap,
    pub body: Vec<u8>,
}

impl Res {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or(serde_json::Value::Null)
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub async fn send(st: &Arc<ApiState>, req: Request<Body>) -> Res {
    let r = crate::router(st.clone()).oneshot(req).await.expect("infallible");
    let status = r.status();
    let headers = r.headers().clone();
    let body = r.into_body().collect().await.expect("body").to_bytes().to_vec();
    Res { status, headers, body }
}

pub fn req(method: &str, uri: &str, sid: Option<&str>) -> axum::http::request::Builder {
    let b = Request::builder().method(method).uri(uri);
    match sid {
        Some(s) => b.header("cookie", format!("pixel_stream_sid={s}")),
        None => b,
    }
}

pub fn json_req(method: &str, uri: &str, sid: Option<&str>, body: serde_json::Value) -> Request<Body> {
    req(method, uri, sid)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

pub fn empty(method: &str, uri: &str, sid: Option<&str>) -> Request<Body> {
    req(method, uri, sid).body(Body::empty()).unwrap()
}
