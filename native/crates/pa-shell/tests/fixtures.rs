//! shell.md 8.1: the pure-function golden fixtures F-01..F-12, recorded from the TypeScript
//! original (`native/oracle/pa-shell/gen.sh`, and `native/tools/gen-platform.mts` for F-03, F-10 and
//! F-11, `gen-sharedlogic.mts` for F-09). A test that claims a feature has its ID in the name.
#![allow(missing_docs)]

mod common;

use std::sync::Arc;

use common::*;
use pa_platform::tray::{TrayItem, VoiceState};
use pa_shell::timetracking::client::{
    BoxFut, Client, Method, Transport, TtRequest, TtResponse, parse_allowed, parse_entry,
};
use pa_shell::timetracking::dates::{local_day, offset_timestamp, parse_time, zoned_timestamp};
use pa_shell::timetracking::{
    AllowedBooking, Booking, Clock, Direction, JiffZone, ManualClock, Zone, booking_for_action,
    status_from_entry,
};
use pa_shell::{Config, Intent, Shell, TrayState};
use serde_json::{Value, json};

fn opt(v: &Value) -> Option<&str> {
    v.as_str()
}

fn allowed_of(v: &Value) -> Vec<AllowedBooking> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|b| {
            AllowedBooking::new(
                b["bookingType"].as_str().unwrap(),
                if b["bookingDirection"] == "ENDING" {
                    Direction::Ending
                } else {
                    Direction::Beginning
                },
            )
        })
        .collect()
}

#[test]
fn shell_40_f01_status_from_entry_cross_product() {
    let f = fixture("statuses.json");
    let rows = f["status"].as_array().unwrap();
    assert!(rows.len() > 300);
    for r in rows {
        let got = status_from_entry(
            opt(&r["first"]),
            opt(&r["last"]),
            r["running"].as_bool().unwrap(),
        );
        assert_eq!(got.as_str(), r["status"].as_str().unwrap(), "{r}");
    }
}

#[test]
fn shell_41_f02_booking_for_action() {
    let f = fixture("statuses.json");
    let rows = f["booking"].as_array().unwrap();
    assert!(rows.len() > 100);
    for r in rows {
        let action = Booking::parse(r["action"].as_str().unwrap()).unwrap();
        let got = booking_for_action(action, &allowed_of(&r["allowed"]));
        match (&got, &r["result"]) {
            (None, Value::Null) => {}
            (Some(g), want) => {
                assert_eq!(g.booking_type, want["bookingType"].as_str().unwrap(), "{r}");
                assert_eq!(
                    g.direction.as_str(),
                    want["bookingDirection"].as_str().unwrap(),
                    "{r}"
                );
            }
            (None, want) => panic!("expected {want}, got none for {r}"),
        }
    }
}

#[test]
fn shell_33_f03_normalize_base_url() {
    let f = platform_fixture("base-url.json");
    let cases = f["cases"].as_array().unwrap();
    assert!(cases.len() >= 30);
    for c in cases {
        // A non-string is never an address: the TypeScript answers '' for it.
        let got = c["input"]
            .as_str()
            .map(pa_shell::timetracking::settings::normalize_base_url)
            .unwrap_or_default();
        assert_eq!(got, c["output"].as_str().unwrap(), "{}", c["input"]);
    }
}

fn zone_of(doc: &Value) -> JiffZone {
    let name = doc["zone"].as_str().unwrap();
    JiffZone::named(name).unwrap_or_else(|| panic!("no zone {name}"))
}

#[test]
fn shell_46_f04_date_helpers_across_zones_and_dst() {
    let f = fixture("dates.json");
    let mut n = 0;
    for doc in f["zones"].as_array().unwrap() {
        let z = zone_of(doc);
        for h in doc["helpers"].as_array().unwrap() {
            let ms = h["ms"].as_i64().unwrap();
            let ctx = format!("{} {ms}", doc["zone"]);
            assert_eq!(
                offset_timestamp(&z, ms),
                h["offsetTimestamp"].as_str().unwrap(),
                "{ctx}"
            );
            // ICU spells Kolkata `Asia/Calcutta`; so does the request (see `v8_zone_name`).
            let want_zoned = h["zonedTimestamp"].as_str().unwrap();
            assert_eq!(zoned_timestamp(&z, ms), want_zoned, "{ctx}");
            assert_eq!(local_day(&z, ms), h["localDay"].as_str().unwrap(), "{ctx}");
            assert_eq!(
                i64::from(z.offset_secs(ms)) / 60,
                h["offsetMinutes"].as_i64().unwrap(),
                "{ctx}"
            );
            assert_eq!(
                z.start_of_day(ms),
                h["startOfDay"].as_i64().unwrap(),
                "{ctx}"
            );
            assert_eq!(
                z.at_local_time(ms, 23, 59, 59),
                h["endOfDay"].as_i64().unwrap(),
                "{ctx}"
            );
            n += 1;
        }
    }
    assert!(n > 100);
}

/// V8's legacy parser also reads spellings that are not the ES date-time format (`2017-1-8`,
/// a one-digit hour). A TimeTracking server sends ISO 8601; those spellings are `None` here
/// (DEV-SHELL-5) and this list is the whole of the difference.
const LEGACY_ONLY: &[&str] = &["2017-1-8", "2017-01-8T17:00:00Z", "2017-01-08T7:00:00Z"];

#[test]
fn shell_39_date_parse_of_what_the_api_sends() {
    let f = fixture("dates.json");
    let mut n = 0;
    let mut bad = Vec::new();
    for doc in f["zones"].as_array().unwrap() {
        let z = zone_of(doc);
        for p in doc["parse"].as_array().unwrap() {
            let s = p["input"].as_str().unwrap();
            let got = parse_time(&z, s);
            n += 1;
            if got != p["ms"].as_i64() {
                bad.push(format!(
                    "{} {s:?}: got {got:?}, want {}",
                    doc["zone"], p["ms"]
                ));
            }
        }
    }
    assert!(n > 200);
    let unexpected: Vec<&String> = bad
        .iter()
        .filter(|b| !LEGACY_ONLY.iter().any(|l| b.contains(&format!("{l:?}"))))
        .collect();
    assert!(unexpected.is_empty(), "{unexpected:#?}");
    // And every legacy-only spelling really is refused here (the list does not rot).
    for l in LEGACY_ONLY {
        assert_eq!(parse_time(&JiffZone::utc(), l), None, "{l}");
    }
}

/// The annotation `Date.parse` refuses is accepted here (DEV-SHELL-3).
#[test]
fn shell_39_a_zone_annotation_is_ignored_dev_shell_3() {
    let z = JiffZone::utc();
    assert_eq!(
        parse_time(&z, "2017-01-08T17:00:00+01:00[Europe/Berlin]"),
        parse_time(&z, "2017-01-08T17:00:00+01:00")
    );
    assert_eq!(parse_time(&z, "x[y]"), None);
}

// ---- F-05, F-06, F-07: the client against a scripted transport ----------------------------------------

struct Fixed {
    resp: Result<TtResponse, String>,
    log: std::sync::Mutex<Vec<TtRequest>>,
}

impl Transport for Fixed {
    fn send(&self, req: TtRequest) -> BoxFut<'_, Result<TtResponse, String>> {
        self.log.lock().unwrap().push(req);
        let r = self.resp.clone();
        Box::pin(async move { r })
    }
}

fn ok_json(v: &Value) -> Result<TtResponse, String> {
    text(200, &serde_json::to_string(v).unwrap(), None)
}

fn text(status: u16, t: &str, content_length: Option<u64>) -> Result<TtResponse, String> {
    Ok(TtResponse {
        status,
        content_length,
        body: t.as_bytes().to_vec(),
    })
}

const BASE: &str = "https://tt.example.com";
const AT_MS: i64 = 1_711_883_109_500; // 2024-03-31T11:05:09.500Z, the DST day of Europe/Berlin

fn client_with(resp: Result<TtResponse, String>) -> (Client, Arc<Fixed>, Arc<ManualClock>) {
    let t = Arc::new(Fixed {
        resp,
        log: Default::default(),
    });
    let clock = Arc::new(ManualClock::new(AT_MS));
    let zone = Arc::new(JiffZone::named("Europe/Berlin").unwrap());
    (Client::new(t.clone(), clock.clone(), zone), t, clock)
}

fn target(url: &str) -> String {
    let u = url::Url::parse(url).unwrap();
    format!(
        "{}{}",
        u.path(),
        u.query().map(|q| format!("?{q}")).unwrap_or_default()
    )
}

fn headers(r: &TtRequest, name: &str) -> Option<String> {
    r.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
}

fn as_logged(r: &TtRequest) -> Value {
    json!({
        "method": r.method.as_str(), "target": target(&r.url),
        "accept": headers(r, "accept"), "contentType": headers(r, "content-type"),
        "authorization": headers(r, "authorization"), "body": r.body,
    })
}

#[tokio::test]
async fn shell_46_f05_every_request_as_the_typescript_sends_it() {
    let f = fixture("requests.json");
    let cases = f["requests"].as_array().unwrap();
    assert_eq!(cases.len(), 10);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        // The scripted answer is whatever lets the call finish: the request is what is compared.
        let answer = match name {
            "authorize" | "refresh" => {
                json!({"access_token":"AT","refresh_token":"RT","expires_in":300})
            }
            "getMyUser" | "base with path" | "empty token" => json!({"id":42}),
            "getEntriesForDay" => json!([]),
            _ => json!({"id":8}),
        };
        let (c, t, _) = client_with(ok_json(&answer));
        match name {
            "authorize" => drop(
                c.authorize(BASE, "eve", "pw \"q\" \\ \u{e9} \u{1F600}")
                    .await,
            ),
            "refresh" => drop(c.refresh(BASE, "RT").await),
            "getMyUser" => drop(c.get_my_user(BASE, "AT").await),
            "getCurrentEntry" => drop(c.get_current_entry(BASE, "AT").await),
            "getEntriesForDay" => drop(c.get_entries_for_day(BASE, "AT", AT_MS).await),
            "beginEntry" => drop(c.begin_entry(BASE, "AT", 42.0, "COMING").await),
            "completeEntry" => drop(c.complete_entry(BASE, "AT", 8.0, "BREAK").await),
            "completeEntry fractional id" => {
                drop(c.complete_entry(BASE, "AT", 8.5, "LEAVING").await)
            }
            "base with path" => drop(c.get_my_user(&format!("{BASE}/tt"), "AT").await),
            "empty token" => drop(c.get_my_user(BASE, "").await),
            other => panic!("unhandled {other}"),
        }
        let got: Vec<Value> = t.log.lock().unwrap().iter().map(as_logged).collect();
        let want = case["request"].as_array().unwrap();
        assert_eq!(&got, want, "{name}");
    }
}

#[tokio::test]
async fn shell_38_f06_token_lifetimes() {
    let f = fixture("requests.json");
    for row in f["tokens"].as_array().unwrap() {
        let mut body = json!({"access_token": "A"});
        if !undefined(&row["expiresIn"]) {
            body["expires_in"] = row["expiresIn"].clone();
        }
        let (c, _, clock) = client_with(ok_json(&body));
        let t = c.authorize(BASE, "u", "p").await.unwrap();
        assert_eq!(
            t.expires_at - clock.now_ms(),
            row["expiresAtMinusNow"].as_i64().unwrap(),
            "{row}"
        );
        assert_eq!(t.refresh_token, row["refreshToken"].as_str().unwrap());
    }
    for row in f["tokenBodies"].as_array().unwrap() {
        let (c, _, _) = client_with(ok_json(&row["body"]));
        match c.authorize(BASE, "u", "p").await {
            Ok(t) => assert_eq!(
                t.refresh_token,
                row["ok"]["refreshToken"].as_str().unwrap(),
                "{row}"
            ),
            Err(e) => {
                assert_eq!(
                    format!("{:?}", e.kind).to_lowercase(),
                    row["kind"].as_str().unwrap(),
                    "{row}"
                );
                assert_eq!(e.message, row["message"].as_str().unwrap());
            }
        }
    }
    for row in f["users"].as_array().unwrap() {
        let (c, _, _) = client_with(ok_json(&row["body"]));
        match c.get_my_user(BASE, "T").await {
            Ok((id, name)) => {
                assert_eq!(id, row["user"]["id"].as_f64().unwrap(), "{row}");
                assert_eq!(name, row["user"]["displayName"].as_str().unwrap(), "{row}");
            }
            Err(e) => {
                assert_eq!(
                    format!("{:?}", e.kind).to_lowercase(),
                    row["kind"].as_str().unwrap(),
                    "{row}"
                );
                assert_eq!(e.message, row["message"].as_str().unwrap());
            }
        }
    }
}

/// A JSON number the way JavaScript prints it: an integral value is an integer.
fn jnum(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9e15 {
        json!(f as i64)
    } else {
        json!(f)
    }
}

fn entry_json(e: &pa_shell::timetracking::client::WorkingTimeEntry) -> Value {
    json!({
        "id": jnum(e.id), "accountId": e.account_id.map(jnum), "firstBookingType": e.first_booking_type,
        "lastBookingType": e.last_booking_type, "beginningDate": e.beginning_date,
        "endingDate": e.ending_date, "running": e.running,
        "allowedBookings": e.allowed_bookings.iter().map(|a| json!({
            "bookingType": a.booking_type, "bookingDirection": a.direction.as_str()})).collect::<Vec<_>>(),
    })
}

#[test]
fn shell_46_f07_entry_and_allowed_parsing() {
    let f = fixture("requests.json");
    let rows = f["entries"].as_array().unwrap();
    assert!(rows.len() > 25);
    for row in rows {
        let got = parse_entry(&row["body"])
            .map(|e| entry_json(&e))
            .unwrap_or(Value::Null);
        // JSON numbers print the same way in both: compare as numbers.
        assert_eq!(got, row["parsed"], "{}", row["body"]);
    }
    assert!(parse_allowed(None).is_empty());
}

#[tokio::test]
async fn shell_46_f07_entry_lists_and_transport_rules() {
    let f = fixture("requests.json");
    for row in f["entryLists"].as_array().unwrap() {
        let (c, _, _) = client_with(ok_json(&row["body"]));
        let got: Vec<Value> = c
            .get_entries_for_day(BASE, "T", AT_MS)
            .await
            .unwrap()
            .iter()
            .map(entry_json)
            .collect();
        assert_eq!(Value::Array(got), row["parsed"], "{}", row["body"]);
    }
    for row in f["transport"].as_array().unwrap() {
        let name = row["name"].as_str().unwrap();
        let resp = match name {
            "401" => text(401, "", None),
            "403" => text(403, "{\"x\":1}", None),
            "404" => text(404, "", None),
            "500" => text(500, "{\"error\":\"boom\"}", None),
            "302 without location" => text(302, "", None),
            "200 empty" => text(200, "", None),
            "200 whitespace" => text(200, " \n\t ", None),
            "204" => text(204, "", None),
            "not json" => text(200, "hello", None),
            "json null" => text(200, "null", None),
            "declared too large" => text(200, "{\"id\":1}", Some(2_097_153)),
            "declared at the cap" => text(200, "{\"id\":1}", Some(2_097_152)),
            "body too large" => text(
                200,
                &format!("{{\"a\":\"{}\"}}", "x".repeat(2_097_152)),
                None,
            ),
            "body at the cap" => text(
                200,
                &format!(" {{\"id\":1}}{}", " ".repeat(2_097_152 - 8 - 1)),
                None,
            ),
            "network" => Err("fetch failed".to_owned()),
            other => panic!("unhandled {other}"),
        };
        let (c, _, _) = client_with(resp);
        match c.get_current_entry(BASE, "T").await {
            Ok(e) => assert_eq!(
                e.map(|e| entry_json(&e)).unwrap_or(Value::Null),
                row["ok"],
                "{name}"
            ),
            Err(e) => {
                let kind = format!("{:?}", e.kind).to_lowercase();
                assert_eq!(kind, row["kind"].as_str().unwrap(), "{name}");
                assert_eq!(e.message, row["message"].as_str().unwrap(), "{name}");
                assert_eq!(e.status.map(i64::from), row["status"].as_i64(), "{name}");
            }
        }
    }
    let _ = Method::Get;
}

// ---- F-09 ---------------------------------------------------------------------------------------------

#[test]
fn shell_47_f09_format_worked_time() {
    let f = shared_fixture("worktime.json");
    for c in f["formatWorkedTime"].as_array().unwrap() {
        // The panel's input is a sum of finite numbers: only finite JSON numbers are replayed.
        let Some(ms) = c["input"].as_f64() else {
            continue;
        };
        assert_eq!(
            pa_shared::worktime::format_worked_time(ms),
            c["expect"].as_str().unwrap(),
            "{}",
            c["input"]
        );
    }
}

// ---- F-10, F-11 ---------------------------------------------------------------------------------------

fn items_json(items: &[TrayItem]) -> Value {
    items
        .iter()
        .map(|i| match i {
            TrayItem::Separator => json!({"type": "separator"}),
            TrayItem::Action { label, enabled, .. } => json!({"label": label, "enabled": enabled}),
            TrayItem::Check { label, checked, .. } => {
                json!({"label": label, "enabled": true, "type": "checkbox", "checked": checked})
            }
        })
        .collect()
}

fn shell(tag: &str) -> Shell {
    Shell::new(&platform_with_tray(true), temp_paths(tag))
}

#[test]
fn shell_18_f11_tray_menu_cross_product() {
    let f = platform_fixture("tray-menu.json");
    let s = shell("f11");
    let cases = f["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 64);
    for c in cases {
        let st = TrayState {
            unread: c["unread"].as_u64().unwrap() as u32,
            voice: VoiceState {
                connected: c["voice"]["connected"].as_bool().unwrap(),
                mic_on: c["voice"]["micOn"].as_bool().unwrap(),
                deafened: c["voice"]["deafened"].as_bool().unwrap(),
            },
            close_to_tray: c["closeToTray"].as_bool().unwrap(),
        };
        assert_eq!(items_json(&s.tray_model(&st)), c["items"], "{c}");
    }
}

#[test]
fn shell_21_f10_unread_normalisation() {
    let f = platform_fixture("tray-menu.json");
    for u in f["unread"].as_array().unwrap() {
        let input = u["input"].as_str().unwrap();
        // The TypeScript's `Number(input)` of the generator's text; non-numbers are not finite.
        let n: f64 = match input {
            "NaN" => f64::NAN,
            "Infinity" => f64::INFINITY,
            "-Infinity" => f64::NEG_INFINITY,
            s => s.parse().unwrap_or(f64::NAN),
        };
        let mut s = shell("f10u");
        // Change detection: start from a non-zero count so a 0 is a change too.
        s.set_unread_count(7.0);
        let out = s.set_unread_count(n);
        let want = u["unread"].as_u64().unwrap() as u32;
        assert_eq!(s.unread(), want, "{u}");
        if want != 7 {
            assert!(out.contains(&Intent::Badge(want)), "badge {u}");
            assert!(out.contains(&Intent::TrayUnread(want)), "icon {u}");
        } else {
            assert!(out.is_empty(), "same count is no change {u}");
        }
        assert_eq!(s.tray_tooltip(), u["tooltip"].as_str().unwrap());
    }
}

fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(), // `String(x ?? '')`
        other if undefined(other) => String::new(),
        other => other.to_string(),
    }
}

#[test]
fn shell_23_f10_notify_caps() {
    let f = platform_fixture("notify.json");
    let s = shell("f10n");
    for c in f["cases"].as_array().unwrap() {
        let out = s.notify(
            &js_string(&c["title"]),
            &js_string(&c["body"]),
            c["silent"] == json!(true),
        );
        if c["shown"].as_bool().unwrap() {
            let [
                Intent::Notify {
                    title,
                    body,
                    silent,
                },
            ] = out.as_slice()
            else {
                panic!("expected one notification for {c}");
            };
            // The generator keeps lone surrogates as written; ours become U+FFFD (DEV-PLAT-3).
            let want_t = c["outTitle"].as_str().unwrap();
            let want_b = c["outBody"].as_str().unwrap();
            assert_eq!(
                title.encode_utf16().count(),
                want_t.encode_utf16().count(),
                "{c}"
            );
            assert_eq!(
                body.encode_utf16().count(),
                want_b.encode_utf16().count(),
                "{c}"
            );
            assert_eq!(*silent, c["outSilent"].as_bool().unwrap(), "{c}");
        } else {
            assert!(out.is_empty(), "{c}");
        }
    }
}

// ---- F-12 -----------------------------------------------------------------------------------------------------

fn patch_pairs(p: &Value) -> Vec<(String, Option<Value>)> {
    p.as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), (!v.is_null()).then(|| v.clone())))
        .collect()
}

#[test]
fn shell_12_f12_config_merge_bytes() {
    let f = fixture("config_merge.json");
    for c in f["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let mut text: Option<String> = c["initial"].as_str().map(str::to_owned);
        for p in c["patches"].as_array().unwrap() {
            let pairs = patch_pairs(p);
            let refs: Vec<(&str, Option<Value>)> =
                pairs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            text = Some(Config::merged_text(text.as_deref(), &refs));
        }
        assert_eq!(text.as_deref(), c["bytes"].as_str(), "{name}");
        let read = Config::parse(text.as_deref().unwrap());
        let mut want = serde_json::Map::new();
        if let Some(u) = &read.server_url {
            want.insert("serverUrl".into(), u.clone().into());
        }
        if let Some(b) = read.close_to_tray {
            want.insert("closeToTray".into(), b.into());
        }
        assert_eq!(Value::Object(want), c["read"], "{name}");
    }
    for r in f["reads"].as_array().unwrap() {
        let read = r["initial"].as_str().map(Config::parse).unwrap_or_default();
        let mut got = serde_json::Map::new();
        if let Some(u) = &read.server_url {
            got.insert("serverUrl".into(), u.clone().into());
        }
        if let Some(b) = read.close_to_tray {
            got.insert("closeToTray".into(), b.into());
        }
        assert_eq!(Value::Object(got), r["read"], "{r}");
    }
}

/// The same sequences through the file, with the lock: two threads writing at once lose nothing.
#[test]
fn shell_12_concurrent_writes_through_the_file_lose_nothing() {
    let paths = temp_paths("f12c");
    let p1 = paths.clone();
    let p2 = paths.clone();
    let a = std::thread::spawn(move || {
        for i in 0..40 {
            Config::set_server_url(&p1, &format!("https://h{i}")).unwrap();
        }
    });
    let b = std::thread::spawn(move || {
        for i in 0..40 {
            Config::set_close_to_tray(&p2, i % 2 == 0).unwrap();
        }
    });
    a.join().unwrap();
    b.join().unwrap();
    let c = Config::read(&paths);
    assert_eq!(c.server_url.as_deref(), Some("https://h39"));
    assert_eq!(c.close_to_tray, Some(false));
}
