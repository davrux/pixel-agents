//! The two call models of scene.md 3.25, recorded from `toggleConference`, `onConferenceMembers`,
//! `onMeetingAreaMembers`, `joinMeetingAreaVideo`, the two token handlers and the local teardowns
//! run from their own source. The media (LiveKit) is not here: each TypeScript side effect is
//! mapped to the intent that asks for it and the two lists are compared.
#![allow(missing_docs)]

mod common;

use common::*;
use pa_scene::{CallIntent, CallKind, DialogRequest, SceneIntent};
use pa_wire::ServerMsg;
use serde_json::{Value, json};

fn kind_name(k: CallKind) -> &'static str {
    match k {
        CallKind::Conference => "conference",
        CallKind::MeetingArea => "meetingArea",
    }
}

/// The TypeScript effect entries (`fx`) that the intent stands for. A `disconnect` is left out
/// on both sides: the TypeScript only reaches it when a media instance exists.
fn effects(intents: &[SceneIntent]) -> Vec<Value> {
    let mut v = Vec::new();
    for i in intents {
        let SceneIntent::Call(c) = i else { continue };
        match c {
            CallIntent::Connect {
                kind,
                title,
                url,
                token,
                video,
            } => {
                if *kind == CallKind::Conference {
                    v.push(json!(["open", title]));
                }
                v.push(json!(["connect", url, token, video]));
            }
            CallIntent::NotConfigured { kind, title } => {
                let msg = "Video not configured on the server.";
                match kind {
                    CallKind::Conference => {
                        v.push(json!(["open", title]));
                        v.push(json!(["state", msg]));
                    }
                    CallKind::MeetingArea => v.push(json!(["areaState", msg])),
                }
            }
            CallIntent::MumbleSuspend { kind, suspend } => {
                v.push(json!([
                    if *suspend { "suspend" } else { "resume" },
                    kind_name(*kind)
                ]));
            }
            CallIntent::Leave(CallKind::Conference) => v.push(json!(["close"])),
            CallIntent::Leave(CallKind::MeetingArea) => {
                v.push(json!(["close"]));
                v.push(json!(["visible", false]));
                v.push(json!(["areaState", null]));
            }
            CallIntent::ShowMeetingArea { title } => {
                v.push(json!(["title", title]));
                v.push(json!(["visible", true]));
            }
            CallIntent::Elsewhere(list) => v.push(json!(["elsewhere", list])),
        }
    }
    v.sort_by_key(Value::to_string);
    v
}

fn fx_of(step: &Value) -> Vec<Value> {
    let mut v: Vec<Value> = step["fx"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e[0] != "disconnect")
        .cloned()
        .collect();
    v.sort_by_key(Value::to_string);
    v
}

/// The server ignores `name` on these two messages (it reads col, row and source), and the typed
/// message does not carry it.
fn drop_name(sends: Vec<(String, Value)>) -> Vec<(String, Value)> {
    sends
        .into_iter()
        .map(|(t, mut p)| {
            if matches!(t.as_str(), "meetingRoomToken" | "meetingRoomLeave")
                && let Some(o) = p.as_object_mut()
            {
                o.remove("name");
            }
            (t, p)
        })
        .collect()
}

#[test]
fn scene_29_conference_and_meeting_area_state_machines_match() {
    let fx = load(&local_fixtures().join("calls.json"));
    let me = 2_000_001;
    let mut steps_checked = 0;
    for (n, script) in fx["scripts"].as_array().unwrap().iter().enumerate() {
        let sc = json!({"map": "uponu", "view": {"w": 1400, "h": 813}, "me": me, "chars": [{"id": me, "x": 100, "y": 100, "skin": "char_0"}], "skins": {"char_0": {"w": 16, "h": 32}}});
        let mut w = make_world(&sc);
        for (k, st) in script["steps"].as_array().unwrap().iter().enumerate() {
            let at = format!("script {n} step {k}: {st}");
            let mut intents: Vec<SceneIntent> = match st["op"].as_str().unwrap() {
                "toggle" => {
                    let name = st["name"].as_str().map(str::to_owned);
                    let first = w.scene.toggle_conference_at(
                        st["col"].as_i64().unwrap() as i32,
                        st["row"].as_i64().unwrap() as i32,
                        name,
                    );
                    // "Join the conference ...?" is confirmed, as the harness's confirmDialog does
                    let mut all = Vec::new();
                    for i in first {
                        if let SceneIntent::Open(DialogRequest::ConfirmConference {
                            col,
                            row,
                            name,
                            label,
                        }) = &i
                        {
                            assert!(
                                label.starts_with("Monitor (")
                                    || name.is_some()
                                    || !label.is_empty()
                            );
                            all.extend(w.scene.confirm_conference(*col, *row, name.clone()));
                        }
                        all.push(i);
                    }
                    all
                }
                "members" => {
                    let m = if st["source"] == "tile" {
                        json!({"type": "meetingRoomMembers", "source": "tile", "col": st["col"], "row": st["row"], "members": st["members"]})
                    } else {
                        let members: Vec<Value> = st["ids"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|id| json!({"id": id, "name": format!("p{id}")}))
                            .collect();
                        json!({"type": "meetingRoomMembers", "source": st["source"], "col": st["col"], "row": st["row"], "members": members})
                    };
                    w.scene.on_message(ServerMsg::MeetingRoomMembers(m))
                }
                "token" => {
                    let mut m = st.clone();
                    m["type"] = json!("meetingRoomToken");
                    w.scene.on_message(ServerMsg::MeetingRoomToken(m))
                }
                "hangup" => w.scene.leave_meeting_area(),
                other => panic!("{other}"),
            };
            intents.retain(|i| !matches!(i, SceneIntent::Open(_)));
            let want_sends: Vec<(String, Value)> = st["sent"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| (m["type"].as_str().unwrap().into(), m["payload"].clone()))
                .collect();
            assert_eq!(drop_name(sends(&intents)), drop_name(want_sends), "{at}");
            assert_eq!(effects(&intents), fx_of(st), "{at}");
            let s = &st["state"];
            let c = w.scene.calls();
            let rec = |r: Option<&pa_scene::ConfRecord>| {
                r.map(|r| json!({"col": r.col, "row": r.row, "name": r.name}))
            };
            // the recorder tags a JS `undefined` as {"$undefined": true}
            let norm = |v: &Value| -> Value {
                if v.is_null() {
                    return Value::Null;
                }
                let name = match v.get("name") {
                    Some(n) if n.is_string() => n.clone(),
                    _ => Value::Null,
                };
                json!({"col": v["col"], "row": v["row"], "name": name})
            };
            assert_eq!(
                rec(c.conference()).unwrap_or(Value::Null),
                norm(&s["conf"]),
                "{at}: myConference"
            );
            assert_eq!(
                rec(c.pending()).unwrap_or(Value::Null),
                norm(&s["pending"]),
                "{at}: pendingConference"
            );
            assert_eq!(
                c.meeting_area()
                    .map(|(a, b)| json!({"col": a, "row": b}))
                    .unwrap_or(Value::Null),
                s["area"],
                "{at}: myMeetingArea"
            );
            assert_eq!(
                c.meeting_area_key()
                    .map(|k| json!(k))
                    .unwrap_or(Value::Null),
                s["areaKey"],
                "{at}: myMeetingAreaKey"
            );
            steps_checked += 1;
        }
    }
    assert!(steps_checked >= 39, "{steps_checked}");
    // a named tile area's name rides on the popup title
    if let Some(a) = fx["areaAt"].as_object() {
        let sc = json!({"map": "uponu", "view": {"w": 1400, "h": 813}, "me": me, "chars": [{"id": me, "x": 100, "y": 100, "skin": "char_0"}], "skins": {"char_0": {"w": 16, "h": 32}}});
        let mut w = make_world(&sc);
        let i = w.scene.on_message(ServerMsg::MeetingRoomMembers(json!({"source": "tile", "col": a["col"], "row": a["row"], "members": [{"id": me, "name": "me", "col": a["col"], "row": a["row"]}]})));
        assert!(
            i.contains(&SceneIntent::Call(CallIntent::ShowMeetingArea {
                title: Some(a["name"].as_str().unwrap().to_owned())
            })),
            "{i:?}"
        );
    }
}
