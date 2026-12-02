//! T-01 (shell.md 8.2): the TimeTracking service against a scripted HTTP server. The scenarios were
//! run through the REAL `service.ts` by `native/oracle/pa-shell/gen.sh`; here the same scripts are
//! served over loopback by a small HTTP server, the real reqwest transport talks to it, and the
//! recorded request transcript (method, path and query, `Accept`, `Content-Type`,
//! `Authorization`, body), every step's result, every pushed snapshot and the files after each step
//! must equal the TypeScript's. `snapshots.json` is the same format over entries on the dates of
//! five zones (F-08).
#![allow(missing_docs)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use pa_platform::AppPaths;
use pa_platform::SecretStore;
use pa_shell::timetracking::client::ReqwestTransport;
use pa_shell::timetracking::settings::{PASSWORD_KEY, SettingsPatch, SettingsView};
use pa_shell::timetracking::{Deps, JiffZone, ManualClock, TimeTracking};
use serde_json::{Value, json};

fn view_json(v: &SettingsView) -> Value {
    json!({
        "baseUrl": v.base_url, "username": v.username, "hasPassword": v.has_password,
        "keychainAvailable": v.keychain_available, "configured": v.configured,
    })
}

fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => pa_shared::js::number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".to_owned(),
        other => other.to_string(),
    }
}

/// `ttSetSettings`'s own reading of an untrusted patch: a non-object is `{}`, an address and a
/// user name are `String(x)`, a password only when it is a string.
fn patch_of(arg: &Value) -> SettingsPatch {
    let Some(o) = arg.as_object().filter(|_| !undefined(arg)) else {
        return SettingsPatch::default();
    };
    SettingsPatch {
        base_url: o.get("baseUrl").map(js_string),
        username: o.get("username").map(js_string),
        password: o.get("password").and_then(Value::as_str).map(str::to_owned),
    }
}

/// The two parallel reads of a refresh may reach the server in either order; both orders are the
/// same transcript.
fn canon(v: Vec<Value>) -> Vec<Value> {
    // The status read is two concurrent GETs, so their arrival order is a race; order within each
    // run of GETs (bounded by writes) is not part of the contract, the multiset is.
    let key = |r: &Value| -> u8 {
        let t = r["target"].as_str().unwrap_or("");
        if r["method"] != "GET" {
            3
        } else if t.starts_with("/api/working_time/entries/current") {
            0
        } else if t.starts_with("/api/working_time/entries?") {
            1
        } else {
            2
        }
    };
    let mut out = Vec::with_capacity(v.len());
    let mut run: Vec<Value> = Vec::new();
    for r in v {
        if key(&r) == 3 {
            run.sort_by_key(key);
            out.append(&mut run);
            out.push(r);
        } else {
            run.push(r);
        }
    }
    run.sort_by_key(key);
    out.append(&mut run);
    out
}

fn files_json(paths: &AppPaths, secrets: &MemSecrets) -> Value {
    let settings = std::fs::read_to_string(paths.data_dir.join("timetracking.json")).ok();
    let password = secrets.get(PASSWORD_KEY).unwrap();
    json!({"settings": settings, "password": password})
}

async fn replay(sc: &Value, zone: &str) {
    let name = sc["name"].as_str().unwrap();
    let ctx = |extra: &str| format!("[{zone}] {name}: {extra}");
    let script = sc["routes"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                v.as_array()
                    .unwrap()
                    .iter()
                    .map(Resp::from_fixture)
                    .collect(),
            )
        })
        .collect();
    let server = Server::start(script).await;
    let paths = temp_paths("scn");
    let secrets = MemSecrets::new(sc["keychain"].as_bool().unwrap_or(true));
    let mut configured = false;
    if let Some(s) = sc["settings"].as_object() {
        std::fs::write(
            paths.data_dir.join("timetracking.json"),
            format!(
                "{{\"baseUrl\":{},\"username\":{}}}",
                serde_json::to_string(&s["baseUrl"]).unwrap(),
                serde_json::to_string(&s["username"]).unwrap()
            ),
        )
        .unwrap();
        if let Some(p) = s.get("password").and_then(Value::as_str) {
            secrets.set(PASSWORD_KEY, p).unwrap();
            configured = true;
        }
    }
    let timeout = sc["timeoutMs"]
        .as_u64()
        .map_or(Duration::from_secs(10), |_| Duration::from_millis(400));
    let clock = Arc::new(ManualClock::new(sc["now"].as_i64().unwrap()));
    let (h, mut rx) = TimeTracking::start(
        &tokio::runtime::Handle::current(),
        Deps {
            paths: paths.clone(),
            secrets: secrets.clone(),
            clock: clock.clone(),
            zone: Arc::new(JiffZone::named(zone).unwrap()),
            transport: Arc::new(RewriteTransport {
                inner: ReqwestTransport::with_timeout(timeout),
                origin: format!("http://{}", server.addr),
            }),
        },
    );
    let drain =
        |rx: &mut tokio::sync::mpsc::UnboundedReceiver<pa_shell::timetracking::WorkSnapshot>| {
            let mut v = Vec::new();
            while let Ok(s) = rx.try_recv() {
                v.push(s.to_json());
            }
            v
        };

    // Boot: with an account the poller starts and refreshes at once, with no window and no user
    // action; its push reaches whoever listens.
    let want_boot = sc["boot"]["pushes"].as_array().unwrap();
    let mut boot_pushes = Vec::new();
    if configured {
        let first = tokio::time::timeout(Duration::from_secs(15), rx.recv())
            .await
            .unwrap_or_else(|_| panic!("{}", ctx("no boot push")));
        boot_pushes.push(first.expect("event stream").to_json());
    } else {
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    boot_pushes.extend(drain(&mut rx));
    assert_eq!(&boot_pushes, want_boot, "{}", ctx("boot pushes"));
    let want: Vec<Value> = sc["boot"]["requests"].as_array().unwrap().clone();
    let got: Vec<Value> = server.take_log().iter().map(Logged::to_json).collect();
    assert_eq!(canon(got), canon(want), "{}", ctx("boot requests"));
    assert_eq!(
        h.polling(),
        configured,
        "{}",
        ctx("poller runs exactly while configured")
    );

    for (i, step) in sc["steps"].as_array().unwrap().iter().enumerate() {
        let call = step["call"].as_str().unwrap();
        let arg = &step["arg"];
        clock.advance(step["advanceMs"].as_i64().unwrap_or(0));
        let result = match call {
            "getSettings" => view_json(&h.get_settings()),
            "setSettings" => match h.set_settings(patch_of(arg)).await {
                Ok(s) => {
                    json!({"ok": true, "view": view_json(&s.view), "displayName": s.display_name})
                }
                Err(e) => json!({"ok": false, "error": e}),
            },
            "disconnect" => view_json(&h.disconnect()),
            "getStatus" => h.get_status().await.to_json(),
            "book" => match h.book_named(arg.as_str().unwrap_or("")).await {
                Ok(s) => json!({"ok": true, "snapshot": s.to_json()}),
                Err(e) => json!({"ok": false, "error": e}),
            },
            other => panic!("unhandled call {other}"),
        };
        let at = |what: &str| ctx(&format!("step {i} {call} {what}"));
        assert_eq!(result, step["result"], "{}", at("result"));
        let got: Vec<Value> = server.take_log().iter().map(Logged::to_json).collect();
        let want: Vec<Value> = step["requests"].as_array().unwrap().clone();
        assert_eq!(canon(got), canon(want), "{}", at("requests"));
        assert_eq!(
            Value::Array(drain(&mut rx)),
            step["pushes"],
            "{}",
            at("pushes")
        );
        assert_eq!(
            files_json(&paths, &secrets),
            step["files"],
            "{}",
            at("files")
        );
    }
    h.shutdown();
    assert!(!h.polling());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shell_46_t01_request_transcripts_and_results_equal_the_typescript() {
    let f = fixture("scenarios.json");
    let zone = f["zone"].as_str().unwrap();
    let list = f["scenarios"].as_array().unwrap();
    assert!(list.len() >= 38, "{}", list.len());
    for sc in list {
        replay(sc, zone).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shell_39_f08_snapshot_derivation_in_five_zones() {
    let f = fixture("snapshots.json");
    let mut n = 0;
    for doc in f["zones"].as_array().unwrap() {
        let zone = doc["zone"].as_str().unwrap();
        for sc in doc["scenarios"].as_array().unwrap() {
            replay(sc, zone).await;
            n += 1;
        }
    }
    assert!(n >= 100, "{n}");
}
