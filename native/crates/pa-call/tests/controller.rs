//! Recorded `meetingRoomMembers` sequences drive the controller to the message transcript of the
//! TypeScript client (conference.md 4.1, 4.2, WIRE-27, WIRE-42).

use pa_call::scene_input::SceneCallIntent;
use pa_call::{CallController, Intent, Phase, Status};
use pa_conference::{CallEvent, DataPacket, Participant};
use pa_wire::{CallSource, ClientMsg, ServerMsg, Tile};
use serde_json::{Value, json};

const ME: i32 = 7;

fn t(col: i32, row: i32) -> Tile {
    Tile { col, row }
}

fn roster(source: &str, col: i32, row: i32, members: Value) -> ServerMsg {
    ServerMsg::MeetingRoomMembers(json!({
        "type": "meetingRoomMembers", "source": source, "col": col, "row": row,
        "video": true, "members": members
    }))
}

fn token_reply(source: &str, col: i32, row: i32) -> ServerMsg {
    ServerMsg::MeetingRoomToken(json!({
        "source": source, "col": col, "row": row, "url": "ws://lk", "token": "jwt",
        "room": "r", "video": true
    }))
}

fn names(out: &[Intent]) -> Vec<String> {
    out.iter()
        .map(|i| match i {
            Intent::Send(m) => format!("send:{}", m.type_name()),
            Intent::Connect(_) => "connect".into(),
            Intent::Disconnect => "disconnect".into(),
            Intent::SuspendMumble(b) => format!("mumble:{}", if *b { "suspend" } else { "resume" }),
            other => format!("{other:?}"),
        })
        .collect()
}

fn me(col: i32, row: i32) -> Value {
    json!({"id": ME, "name": "Me", "col": col, "row": row})
}

fn other(id: i32, name: &str, col: i32, row: i32) -> Value {
    json!({"id": id, "name": name, "col": col, "row": row})
}

#[test]
fn monitor_join_transcript() {
    let mut c = CallController::new();
    // Click on the monitor opens the confirm dialog only; nothing is sent yet (CONFERENCE-01).
    let out = c.on_scene_intent(&SceneCallIntent::ClickMonitor {
        at: t(3, 4),
        label: "  ".into(),
    });
    assert!(out.is_empty());
    // The confirm: leave nothing, remember the monitor, walk there.
    let out = c.confirm_join(t(3, 4), "Monitor (3, 4)");
    assert_eq!(names(&out), ["send:actionApproach"]);
    assert_eq!(c.pending().map(|p| p.at), Some(t(3, 4)));
    // A roster without us changes nothing; with us it requests the token (CONFERENCE-03).
    assert!(
        c.on_server_msg(&roster("furniture", 3, 4, json!([])), ME)
            .is_empty()
    );
    let out = c.on_server_msg(
        &roster("furniture", 3, 4, json!([{"id": ME, "name": "Me"}])),
        ME,
    );
    assert_eq!(names(&out), ["send:meetingRoomToken"]);
    match &out[0] {
        Intent::Send(ClientMsg::MeetingRoomToken { source, at }) => {
            assert_eq!((*source, *at), (CallSource::Furniture, t(3, 4)));
        }
        o => panic!("{o:?}"),
    }
    assert!(c.pending().is_none());
    assert_eq!(c.state().phase, Phase::AwaitingToken);
    assert!(c.state().window_open());
    assert_eq!(c.state().window_title(), "📹 Monitor (3, 4)");
    // A reply for another address is ignored (CONFERENCE-09).
    assert!(
        c.on_server_msg(&token_reply("furniture", 9, 9), ME)
            .is_empty()
    );
    // Mumble is suspended BEFORE connect.
    let out = c.on_server_msg(&token_reply("furniture", 3, 4), ME);
    assert_eq!(names(&out), ["mumble:suspend", "connect"]);
    // A duplicate reply does not connect twice.
    assert!(
        c.on_server_msg(&token_reply("furniture", 3, 4), ME)
            .is_empty()
    );
    c.on_call_event(&CallEvent::Connected);
    assert_eq!(c.state().status(), Status::Live);
    // Clicking the monitor again while joined leaves (CONFERENCE-02).
    let out = c.on_scene_intent(&SceneCallIntent::ClickMonitor {
        at: t(3, 4),
        label: "x".into(),
    });
    assert_eq!(
        names(&out),
        ["send:meetingRoomLeave", "disconnect", "mumble:resume"]
    );
    assert!(c.state().active.is_none());
}

#[test]
fn server_removal_tears_the_monitor_call_down() {
    let mut c = CallController::new();
    c.confirm_join(t(3, 4), "m");
    c.on_server_msg(&roster("furniture", 3, 4, json!([{"id": ME}])), ME);
    c.on_server_msg(&token_reply("furniture", 3, 4), ME);
    // Somebody else's roster for another key changes nothing.
    assert!(
        c.on_server_msg(&roster("furniture", 1, 1, json!([])), ME)
            .is_empty()
    );
    // CONFERENCE-06: our id gone from our own call's roster -> local teardown, NO meetingRoomLeave.
    let out = c.on_server_msg(&roster("furniture", 3, 4, json!([])), ME);
    assert_eq!(names(&out), ["disconnect", "mumble:resume"]);
}

#[test]
fn pending_cleared_means_membership_does_nothing() {
    // CONFERENCE-14/15.
    let mut c = CallController::new();
    c.confirm_join(t(3, 4), "m");
    c.on_scene_intent(&SceneCallIntent::ClearPending);
    let out = c.on_server_msg(&roster("furniture", 3, 4, json!([{"id": ME}])), ME);
    assert!(out.is_empty());
    assert!(c.state().active.is_none());
}

#[test]
fn pending_for_another_monitor_does_not_connect() {
    let mut c = CallController::new();
    c.confirm_join(t(3, 4), "m");
    assert!(
        c.on_server_msg(&roster("furniture", 5, 5, json!([{"id": ME}])), ME)
            .is_empty()
    );
    // The server's fallback address for a named area whose anchor vanished is furniture 0,0: with
    // no monitor pending there it must not start anything.
    assert!(
        c.on_server_msg(&roster("furniture", 0, 0, json!([{"id": ME}])), ME)
            .is_empty()
    );
    assert!(c.state().active.is_none());
}

#[test]
fn area_walk_in_and_out() {
    let mut c = CallController::new();
    c.set_area_names([((10, 10), "Lounge".to_owned())].into());
    let out = c.on_server_msg(&roster("tile", 10, 10, json!([me(10, 10)])), ME);
    assert_eq!(names(&out), ["send:meetingRoomToken"]);
    assert!(matches!(
        &out[0],
        Intent::Send(ClientMsg::MeetingRoomToken { source: CallSource::Tile, at }) if *at == t(10, 10)
    ));
    assert_eq!(c.state().popup_title(), "🤝 Lounge");
    assert!(c.state().popup_open());
    assert!(!c.state().window_open());
    let out = c.on_server_msg(&token_reply("tile", 10, 10), ME);
    assert_eq!(names(&out), ["mumble:suspend", "connect"]);
    // Later broadcasts for the same key do not restart (CONFERENCE-04).
    let out = c.on_server_msg(
        &roster("tile", 10, 10, json!([me(10, 10), other(8, "Bob", 10, 10)])),
        ME,
    );
    assert!(out.is_empty());
    // Walking out: the roster drops us -> local teardown without a leave message.
    let out = c.on_server_msg(
        &roster("tile", 10, 10, json!([other(8, "Bob", 10, 10)])),
        ME,
    );
    assert_eq!(names(&out), ["disconnect", "mumble:resume"]);
    assert!(c.area_key().is_none());
}

#[test]
fn walking_from_area_a_into_area_b() {
    // CONFERENCE-16: the old key's roster (without us) arrives BEFORE the new key's.
    let mut c = CallController::new();
    c.on_server_msg(&roster("tile", 10, 10, json!([me(10, 10)])), ME);
    c.on_server_msg(&token_reply("tile", 10, 10), ME);
    let a_gone = c.on_server_msg(&roster("tile", 10, 10, json!([])), ME);
    assert_eq!(names(&a_gone), ["disconnect", "mumble:resume"]);
    let b = c.on_server_msg(&roster("tile", 20, 5, json!([me(20, 5)])), ME);
    assert_eq!(names(&b), ["send:meetingRoomToken"]);
    assert_eq!(c.state().active.map(|k| k.at), Some(t(20, 5)));
    assert_eq!(c.area_key(), Some(t(20, 5)));
    // The old reply for A arriving late is ignored.
    assert!(c.on_server_msg(&token_reply("tile", 10, 10), ME).is_empty());
}

#[test]
fn area_swap_in_the_wrong_order_does_not_leak_the_old_call() {
    let mut c = CallController::new();
    c.on_server_msg(&roster("tile", 10, 10, json!([me(10, 10)])), ME);
    c.on_server_msg(&token_reply("tile", 10, 10), ME);
    let out = c.on_server_msg(&roster("tile", 20, 5, json!([me(20, 5)])), ME);
    assert_eq!(
        names(&out),
        ["disconnect", "mumble:resume", "send:meetingRoomToken"]
    );
    // The late roster of A (without us) is not our call any more.
    assert!(
        c.on_server_msg(&roster("tile", 10, 10, json!([])), ME)
            .is_empty()
    );
    assert!(c.state().active.is_some());
}

#[test]
fn same_named_areas_share_one_call_and_list_who_is_elsewhere() {
    let mut c = CallController::new();
    // One roster, address = canonical anchor (10,10); Bob stands in the twin area at (30,2).
    c.on_server_msg(
        &roster(
            "tile",
            10,
            10,
            json!([
                me(10, 10),
                other(8, "Bob", 30, 2),
                other(9, "Cy", 10, 10),
                other(11, "Di", 31, 2),
                other(12, "Ed", 32, 2),
                other(13, "Flo", 33, 2)
            ]),
        ),
        ME,
    );
    assert_eq!(c.state().elsewhere, ["Bob", "Di", "Ed", "Flo"]);
    assert_eq!(
        c.state().elsewhere_line().as_deref(),
        Some("📍 elsewhere in this room: Bob, Di, Ed +1")
    );
    // A member without a known anchor is not "elsewhere".
    c.on_server_msg(
        &roster(
            "tile",
            10,
            10,
            json!([me(10, 10), {"id": 8, "name": "Bob"}]),
        ),
        ME,
    );
    assert!(c.state().elsewhere.is_empty());
    assert_eq!(c.state().elsewhere_line(), None);
    // The line is NOT cleared when the call ends (CONFERENCE-135).
    c.on_server_msg(
        &roster("tile", 10, 10, json!([me(10, 10), other(8, "Bob", 30, 2)])),
        ME,
    );
    c.on_server_msg(&roster("tile", 10, 10, json!([other(8, "Bob", 30, 2)])), ME);
    assert!(c.state().active.is_none());
    assert_eq!(c.state().elsewhere, ["Bob"]);
}

#[test]
fn hanging_up_does_not_leave_the_area_and_walking_out_and_back_rejoins() {
    let mut c = CallController::new();
    let r = roster("tile", 10, 10, json!([me(10, 10)]));
    c.on_server_msg(&r, ME);
    c.on_server_msg(&token_reply("tile", 10, 10), ME);
    // CONFERENCE-05: hang up (local teardown only; no leave message for an area).
    let out = c.process(vec![Intent::LeaveCall]);
    assert_eq!(names(&out), ["disconnect", "mumble:resume"]);
    assert_eq!(c.area_key(), Some(t(10, 10)));
    // The same roster again: no rejoin.
    assert!(c.on_server_msg(&r, ME).is_empty());
    // Walk out and back in.
    c.on_server_msg(&roster("tile", 10, 10, json!([])), ME);
    assert!(c.area_key().is_none());
    let out = c.on_server_msg(&r, ME);
    assert_eq!(names(&out), ["send:meetingRoomToken"]);
}

#[test]
fn one_call_at_a_time() {
    // CONFERENCE-07: in a monitor call, an area join leaves the monitor first.
    let mut c = CallController::new();
    c.confirm_join(t(3, 4), "m");
    c.on_server_msg(&roster("furniture", 3, 4, json!([{"id": ME}])), ME);
    c.on_server_msg(&token_reply("furniture", 3, 4), ME);
    let out = c.on_server_msg(&roster("tile", 10, 10, json!([me(10, 10)])), ME);
    assert_eq!(
        names(&out),
        [
            "send:meetingRoomLeave",
            "disconnect",
            "mumble:resume",
            "send:meetingRoomToken"
        ]
    );
    assert!(matches!(&out[0], Intent::Send(ClientMsg::MeetingRoomLeave(a)) if *a == t(3, 4)));
    assert_eq!(c.state().active.map(|k| k.source), Some(CallSource::Tile));
    // And joining a monitor while in an area leaves the area first (locally).
    c.on_server_msg(&token_reply("tile", 10, 10), ME);
    let out = c.confirm_join(t(3, 4), "m");
    assert_eq!(
        names(&out),
        ["disconnect", "mumble:resume", "send:actionApproach"]
    );
    assert_eq!(c.area_key(), Some(t(10, 10)));
}

#[test]
fn not_configured_never_connects_or_suspends() {
    let mut c = CallController::new();
    c.on_server_msg(&roster("tile", 10, 10, json!([me(10, 10)])), ME);
    let out = c.on_server_msg(
        &ServerMsg::MeetingRoomToken(
            json!({"source":"tile","col":10,"row":10,"error":"not-configured"}),
        ),
        ME,
    );
    assert!(out.is_empty());
    assert_eq!(c.state().phase, Phase::Unconfigured);
    assert_eq!(
        c.state().status(),
        Status::Error("Video not configured on the server.".into())
    );
    // A reply without url/token is the same.
    let mut c = CallController::new();
    c.confirm_join(t(1, 1), "m");
    c.on_server_msg(&roster("furniture", 1, 1, json!([{"id": ME}])), ME);
    let out = c.on_server_msg(&ServerMsg::MeetingRoomToken(json!({"col":1,"row":1})), ME);
    assert!(out.is_empty());
    assert_eq!(c.state().phase, Phase::Unconfigured);
    // Leaving an unconfigured call sends no Disconnect and no resume.
    let out = c.process(vec![Intent::LeaveCall]);
    assert_eq!(names(&out), ["send:meetingRoomLeave"]);
}

#[test]
fn video_false_is_carried() {
    let mut c = CallController::new();
    c.on_server_msg(&roster("tile", 2, 2, json!([me(2, 2)])), ME);
    let out = c.on_server_msg(
        &ServerMsg::MeetingRoomToken(
            json!({"source":"tile","col":2,"row":2,"url":"u","token":"t","video":false}),
        ),
        ME,
    );
    assert!(matches!(&out[1], Intent::Connect(r) if !r.video));
    assert!(!c.state().video);
}

#[test]
fn m_key_needs_a_call_object_not_a_connected_one() {
    let mut c = CallController::new();
    assert!(c.on_scene_intent(&SceneCallIntent::MicKey).is_empty());
    c.on_server_msg(&roster("tile", 2, 2, json!([me(2, 2)])), ME);
    // Awaiting the token: no call object yet.
    assert!(c.on_scene_intent(&SceneCallIntent::MicKey).is_empty());
    c.on_server_msg(&token_reply("tile", 2, 2), ME);
    // Connecting, not connected: still toggles.
    assert_eq!(
        c.on_scene_intent(&SceneCallIntent::MicKey),
        [Intent::Mic(true)]
    );
    c.on_call_event(&CallEvent::State(pa_conference::decide::CallState {
        connected: true,
        mic_on: true,
        ..Default::default()
    }));
    assert_eq!(
        c.on_scene_intent(&SceneCallIntent::MicKey),
        [Intent::Mic(false)]
    );
}

#[test]
fn screen_share_forces_expand_and_minimise_keeps_the_call() {
    let mut c = CallController::new();
    c.on_server_msg(&roster("tile", 2, 2, json!([me(2, 2)])), ME);
    c.on_server_msg(&token_reply("tile", 2, 2), ME);
    assert!(c.state().popup_open());
    c.on_call_event(&CallEvent::Screens(1));
    assert!(c.state().window_open() && !c.state().popup_open());
    assert_eq!(c.state().window_title(), "📹 Meeting area");
    let out = c.process(vec![Intent::Minimise]);
    assert!(out.is_empty());
    assert!(c.state().popup_open());
    // Expand and minimise keep chat (DEV-CALL-3).
    c.on_call_event(&CallEvent::Data {
        from: "Bob".into(),
        identity: "p1".into(),
        packet: DataPacket::Chat {
            text: "hi".into(),
            at: Some(1.0),
        },
        local: false,
    });
    c.process(vec![Intent::Expand]);
    assert_eq!(c.state().chat.len(), 1);
}

#[test]
fn unrequested_disconnect_keeps_mumble_suspended_and_says_so() {
    let mut c = CallController::new();
    c.on_server_msg(&roster("tile", 2, 2, json!([me(2, 2)])), ME);
    c.on_server_msg(&token_reply("tile", 2, 2), ME);
    c.on_call_event(&CallEvent::Connected);
    c.on_call_event(&CallEvent::Disconnected("network".into()));
    assert_eq!(c.state().phase, Phase::Dropped);
    assert_eq!(c.state().status(), Status::Disconnected);
    assert!(c.state().mumble_suspended);
    assert!(c.state().popup_open());
}

#[test]
fn chat_log_is_capped_and_toasts_time_out() {
    let mut c = CallController::new();
    c.on_server_msg(&roster("tile", 2, 2, json!([me(2, 2)])), ME);
    c.on_server_msg(&token_reply("tile", 2, 2), ME);
    for i in 0..205 {
        c.on_call_event(&CallEvent::Data {
            from: "Bob".into(),
            identity: "p1".into(),
            packet: DataPacket::Chat {
                text: format!("m{i}"),
                at: None,
            },
            local: false,
        });
    }
    assert_eq!(c.state().chat.len(), 200);
    assert_eq!(c.state().chat.front().map(|l| l.text.as_str()), Some("m5"));
    // Toast: visible 4000 ms, gone at 4500, replaced by the next notice.
    c.set_now(1000);
    c.on_call_event(&CallEvent::Notice("one".into()));
    c.set_now(1000 + 3999);
    assert_eq!(
        c.state()
            .toast
            .as_ref()
            .and_then(|t| t.opacity(c.state().now_ms)),
        Some(1.0)
    );
    assert_eq!(c.next_deadline(), Some(5000));
    c.set_now(1000 + 4250);
    let o = c
        .state()
        .toast
        .as_ref()
        .and_then(|t| t.opacity(c.state().now_ms))
        .unwrap();
    assert!((o - 0.5).abs() < 1e-3, "{o}");
    c.on_call_event(&CallEvent::Notice("two".into()));
    assert_eq!(
        c.state().toast.as_ref().map(|t| t.text.as_str()),
        Some("two")
    );
    c.set_now(1000 + 4250 + 4499);
    assert!(c.state().toast.is_some());
    c.set_now(1000 + 4250 + 4500);
    assert!(c.state().toast.is_none());
}

#[test]
fn reactions_spawn_effects_within_the_caps_and_play_the_jingle() {
    let mut c = CallController::new();
    c.on_server_msg(&roster("tile", 2, 2, json!([me(2, 2)])), ME);
    c.on_server_msg(&token_reply("tile", 2, 2), ME);
    c.set_now(100);
    let ev = |r: &str| CallEvent::Data {
        from: "Bob".into(),
        identity: "p1".into(),
        packet: DataPacket::Reaction { r: r.into() },
        local: false,
    };
    let out = c.on_call_event(&ev("party"));
    assert_eq!(out, [Intent::Jingle("party".into())]);
    assert_eq!(c.state().fx.particles.len(), 11);
    assert_eq!(
        c.state().fx.hero.as_ref().map(|h| h.name.as_str()),
        Some("Bob")
    );
    assert_eq!(c.state().fx.badges.len(), 1);
    // Unknown ids are ignored.
    assert!(c.on_call_event(&ev("nope")).is_empty());
    for _ in 0..12 {
        c.on_call_event(&ev("up"));
    }
    assert_eq!(c.state().fx.particles.len(), 90);
    assert_eq!(c.state().fx.badges.len(), 1, "one badge per sender");
    // Hero 1700 ms, badge 2600 ms, particles within 4200 ms.
    c.set_now(100 + 1700);
    assert!(c.state().fx.hero.is_none());
    c.set_now(100 + 2600);
    assert!(c.state().fx.badges.is_empty());
    c.set_now(100 + 4200);
    assert!(c.state().fx.particles.is_empty());
}

#[test]
fn participants_and_subtitle() {
    let mut c = CallController::new();
    c.on_server_msg(&roster("tile", 2, 2, json!([me(2, 2)])), ME);
    c.on_server_msg(&token_reply("tile", 2, 2), ME);
    let p = |id: &str, local| Participant {
        identity: id.into(),
        name: id.into(),
        speaking: false,
        mic_muted: false,
        camera: true,
        screen: false,
        is_local: local,
        volume: 1.0,
        muted_locally: false,
    };
    assert_eq!(c.state().subtitle(), "");
    c.on_call_event(&CallEvent::Participants(vec![p("a", true)]));
    assert_eq!(c.state().subtitle(), "· 1 person");
    c.on_call_event(&CallEvent::Participants(vec![p("a", true), p("b", false)]));
    assert_eq!(c.state().subtitle(), "· 2 people");
}

#[test]
fn events_after_teardown_are_ignored() {
    let mut c = CallController::new();
    assert!(
        c.on_call_event(&CallEvent::Notice("late".into()))
            .is_empty()
    );
    assert!(c.state().toast.is_none());
}

#[test]
fn kiosk_flow_remembers_the_kiosk_and_drops_stale_replies() {
    // CONFERENCE-31.
    let mut c = CallController::new();
    let list = ServerMsg::MeetingRoomList(json!({"rooms": [
        {"slug":"abcdefghijkl","label":"","createdAt":1,"expiresAt":2e12,"hasPassword":true,"expired":false}]}));
    // A reply with no remembered kiosk is dropped.
    c.on_server_msg(&list, ME);
    assert!(c.dialogs.rooms().is_empty());
    let out = c.on_server_msg(
        &ServerMsg::ActionReady {
            kind: "meetingManager".into(),
            at: t(5, 6),
            url: None,
        },
        ME,
    );
    assert_eq!(out, [Intent::Send(ClientMsg::MeetingRoomList)]);
    assert_eq!(c.dialogs.kiosk, Some(t(5, 6)));
    c.on_server_msg(&list, ME);
    assert_eq!(c.dialogs.rooms().len(), 1);
    assert_eq!(
        c.dialogs.kiosk, None,
        "each reply consumes the remembered kiosk"
    );
    // Other action kinds are not ours.
    assert!(
        c.on_server_msg(
            &ServerMsg::ActionReady {
                kind: "timeClock".into(),
                at: t(1, 1),
                url: None
            },
            ME
        )
        .is_empty()
    );
    // Delete: a row that is gone is a no-op; success removes; error resets.
    c.on_server_msg(&ServerMsg::MeetingRoomDeleted(json!({"slug":"zzz"})), ME);
    c.on_server_msg(
        &ServerMsg::MeetingRoomDeleted(json!({"slug":"abcdefghijkl","error":"not found"})),
        ME,
    );
    assert_eq!(c.dialogs.rooms().len(), 1);
    c.on_server_msg(
        &ServerMsg::MeetingRoomDeleted(json!({"slug":"abcdefghijkl"})),
        ME,
    );
    assert!(c.dialogs.rooms().is_empty());
}

#[test]
fn scene_reset_forgets_everything_local() {
    let mut c = CallController::new();
    c.on_server_msg(&roster("tile", 2, 2, json!([me(2, 2)])), ME);
    c.on_server_msg(&token_reply("tile", 2, 2), ME);
    let out = c.on_scene_intent(&SceneCallIntent::Reset);
    assert_eq!(names(&out), ["disconnect", "mumble:resume"]);
    assert!(c.area_key().is_none());
}
