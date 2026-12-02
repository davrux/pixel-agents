//! A small STATEFUL homeserver for the encryption flows: account data (secret storage), device and
//! cross-signing keys, the key backup version. It sits beside `MatrixMockServer`'s own mocks on the
//! same wiremock server, so the SDK talks to something that remembers what it was told — which is
//! what lets a recovery key created by one device be entered on another.
#![allow(dead_code, missing_docs)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use matrix_sdk::test_utils::mocks::MatrixMockServer;
use matrix_sdk::test_utils::wiremock::matchers::{method, path_regex};
use matrix_sdk::test_utils::wiremock::{Mock, Request, ResponseTemplate};
use serde_json::{Value, json};

#[derive(Default)]
pub struct HsState {
    pub account_data: HashMap<String, Value>,
    pub device_keys: HashMap<String, Value>,
    pub cross_signing: HashMap<String, Value>,
    pub backup: Option<Value>,
    pub backup_version: u32,
    /// Answer account-data reads with this status instead (a failing homeserver).
    pub fail_account_data: Option<u16>,
    /// Demand user-interactive auth with a password flow for the device-signing upload.
    pub uia_password: bool,
    pub requests: Vec<String>,
    /// Other users' devices, `user -> device -> device_keys` (answered by `keys/query`).
    pub other_devices: HashMap<String, HashMap<String, Value>>,
    /// One-time keys handed out by `keys/claim`, `user -> device -> signed key object`.
    pub claimable: HashMap<String, HashMap<String, Value>>,
}

#[derive(Clone, Default)]
pub struct FakeHs(pub Arc<Mutex<HsState>>);

impl FakeHs {
    pub fn lock(&self) -> std::sync::MutexGuard<'_, HsState> {
        self.0.lock().unwrap()
    }

    pub async fn mount(&self, server: &MatrixMockServer, user: &str) {
        let s = server.server();
        let me = user.to_owned();

        let st = self.0.clone();
        Mock::given(method("GET"))
            .and(path_regex(
                r"^/_matrix/client/v3/user/[^/]+/account_data/.+",
            ))
            .respond_with(move |req: &Request| {
                let mut g = st.lock().unwrap();
                g.requests.push(format!("GET {}", req.url.path()));
                if let Some(code) = g.fail_account_data {
                    return ResponseTemplate::new(code)
                        .set_body_json(json!({"errcode": "M_UNKNOWN", "error": "boom"}));
                }
                let ty = req.url.path().rsplit('/').next().unwrap_or("").to_owned();
                match g.account_data.get(&ty) {
                    Some(v) => ResponseTemplate::new(200).set_body_json(v),
                    None => ResponseTemplate::new(404).set_body_json(
                        json!({"errcode": "M_NOT_FOUND", "error": "Account data not found"}),
                    ),
                }
            })
            .mount(s)
            .await;

        let st = self.0.clone();
        Mock::given(method("PUT"))
            .and(path_regex(
                r"^/_matrix/client/v3/user/[^/]+/account_data/.+",
            ))
            .respond_with(move |req: &Request| {
                let mut g = st.lock().unwrap();
                g.requests.push(format!("PUT {}", req.url.path()));
                let ty = req.url.path().rsplit('/').next().unwrap_or("").to_owned();
                g.account_data
                    .insert(ty, serde_json::from_slice(&req.body).unwrap_or(Value::Null));
                ResponseTemplate::new(200).set_body_json(json!({}))
            })
            .mount(s)
            .await;

        let st = self.0.clone();
        let m = me.clone();
        Mock::given(method("POST"))
            .and(path_regex(r"^/_matrix/client/v3/keys/upload"))
            .respond_with(move |req: &Request| {
                let mut g = st.lock().unwrap();
                g.requests.push("POST keys/upload".into());
                let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                if let Some(dk) = body.get("device_keys") {
                    let dev = dk["device_id"].as_str().unwrap_or("?").to_owned();
                    g.device_keys.insert(format!("{m}/{dev}"), dk.clone());
                }
                ResponseTemplate::new(200)
                    .set_body_json(json!({"one_time_key_counts": {"signed_curve25519": 50}}))
            })
            .mount(s)
            .await;

        let st = self.0.clone();
        let m = me.clone();
        Mock::given(method("POST"))
            .and(path_regex(r"^/_matrix/client/v3/keys/query"))
            .respond_with(move |_req: &Request| {
                let mut g = st.lock().unwrap();
                g.requests.push("POST keys/query".into());
                let devices: serde_json::Map<String, Value> = g
                    .device_keys
                    .iter()
                    .filter_map(|(k, v)| {
                        k.strip_prefix(&format!("{m}/"))
                            .map(|d| (d.to_owned(), v.clone()))
                    })
                    .collect();
                let mut out = json!({"device_keys": {m.clone(): devices}, "failures": {}});
                for (user, devs) in &g.other_devices {
                    out["device_keys"][user] = json!(devs);
                }
                for (src, dst) in [
                    ("master_key", "master_keys"),
                    ("self_signing_key", "self_signing_keys"),
                    ("user_signing_key", "user_signing_keys"),
                ] {
                    if let Some(k) = g.cross_signing.get(src) {
                        out[dst] = json!({ m.clone(): k });
                    }
                }
                ResponseTemplate::new(200).set_body_json(out)
            })
            .mount(s)
            .await;

        let st = self.0.clone();
        Mock::given(method("POST"))
            .and(path_regex(r"^/_matrix/client/v3/keys/claim"))
            .respond_with(move |_req: &Request| {
                let mut g = st.lock().unwrap();
                g.requests.push("POST keys/claim".into());
                let mut otk = serde_json::Map::new();
                for (user, devs) in &g.claimable {
                    let mut per = serde_json::Map::new();
                    for (dev, key) in devs {
                        per.insert(dev.clone(), json!({ "signed_curve25519:AAAAAQ": key }));
                    }
                    otk.insert(user.clone(), Value::Object(per));
                }
                ResponseTemplate::new(200)
                    .set_body_json(json!({"one_time_keys": otk, "failures": {}}))
            })
            .mount(s)
            .await;

        let st = self.0.clone();
        Mock::given(method("POST"))
            .and(path_regex(
                r"^/_matrix/client/v3/keys/device_signing/upload",
            ))
            .respond_with(move |req: &Request| {
                let mut g = st.lock().unwrap();
                g.requests.push("POST keys/device_signing/upload".into());
                let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                if g.uia_password && body.get("auth").is_none_or(|a| a.get("type").is_none()) {
                    return ResponseTemplate::new(401).set_body_json(json!({
                        "flows": [{"stages": ["m.login.password"]}],
                        "params": {}, "session": "uia-1", "completed": []
                    }));
                }
                if g.uia_password {
                    g.requests.push(format!("UIA auth {}", body["auth"]));
                }
                for k in ["master_key", "self_signing_key", "user_signing_key"] {
                    if let Some(v) = body.get(k) {
                        g.cross_signing.insert(k.to_owned(), v.clone());
                    }
                }
                ResponseTemplate::new(200).set_body_json(json!({}))
            })
            .mount(s)
            .await;

        let st = self.0.clone();
        Mock::given(method("POST"))
            .and(path_regex(r"^/_matrix/client/v3/keys/signatures/upload"))
            .respond_with(move |_req: &Request| {
                st.lock()
                    .unwrap()
                    .requests
                    .push("POST keys/signatures/upload".into());
                ResponseTemplate::new(200).set_body_json(json!({"failures": {}}))
            })
            .mount(s)
            .await;

        let st = self.0.clone();
        Mock::given(method("GET"))
            .and(path_regex(r"^/_matrix/client/v3/room_keys/version"))
            .respond_with(move |_req: &Request| {
                let g = st.lock().unwrap();
                match &g.backup {
                    Some(b) => {
                        let mut b = b.clone();
                        b["version"] = json!(g.backup_version.to_string());
                        b["count"] = json!(0);
                        b["etag"] = json!("0");
                        ResponseTemplate::new(200).set_body_json(b)
                    }
                    None => ResponseTemplate::new(404).set_body_json(
                        json!({"errcode": "M_NOT_FOUND", "error": "No backup found"}),
                    ),
                }
            })
            .mount(s)
            .await;

        let st = self.0.clone();
        Mock::given(method("POST"))
            .and(path_regex(r"^/_matrix/client/v3/room_keys/version"))
            .respond_with(move |req: &Request| {
                let mut g = st.lock().unwrap();
                g.requests.push("POST room_keys/version".into());
                g.backup = serde_json::from_slice(&req.body).ok();
                g.backup_version += 1;
                ResponseTemplate::new(200)
                    .set_body_json(json!({"version": g.backup_version.to_string()}))
            })
            .mount(s)
            .await;

        Mock::given(method("PUT"))
            .and(path_regex(r"^/_matrix/client/v3/room_keys/keys"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"count": 0, "etag": "0"})),
            )
            .mount(s)
            .await;
    }
}
