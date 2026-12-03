//! The homeserver requests behind the room-management operations ([`pa_matrix::model::Ops`]),
//! against matrix-sdk's `MatrixMockServer` over the recorded sync of `fixtures/matrix/rooms.json`
//! (matrix.md 3.3 rows Members, Invite, Leave, Accept, Join, Create DM, Create group, Directory,
//! Profile avatar). Ported from `native/crates/pa-matrix-ui/tests/mock_ops.rs`, plus the
//! `/matrix @user` lookup (MATRIX-01) and room meta (MATRIX-86).

use std::time::Duration;

use pa_matrix::model::Ops;
use pa_matrix::model::ops::History;
use serde_json::{Value, json};

use crate::common::*;

async fn fresh() -> Rig {
    let f = fixture("rooms.json");
    Rig::from_sync(&f["sync"], "@me:hs.test").await
}

async fn within<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), f)
        .await
        .expect("timed out")
}

fn body_of(seen: &[Seen]) -> Value {
    seen.last().expect("a request").body.clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn create_group_sends_the_private_and_public_bodies() {
    let rig = fresh().await;
    rig.route("POST", r"/createRoom$", 200, json!({"room_id": "!new:hs.test"}))
        .await;
    let ops = Ops::new(rig.client.clone());
    // Private: name trimmed, no alias even if one was typed.
    let id = within(ops.create_group("  Team  ", false, Some("ignored")))
        .await
        .expect("created");
    assert_eq!(id, "!new:hs.test");
    let b = body_of(&rig.seen_matching("/createRoom").await);
    assert_eq!(b["name"], "Team");
    assert_eq!(b["preset"], "private_chat");
    // `private` is the default visibility: ruma leaves it out, which the homeserver reads the same.
    assert!(b["visibility"].is_null() || b["visibility"] == "private");
    assert!(b.get("room_alias_name").is_none());
    // Public with an alias; an empty alias is omitted.
    within(ops.create_group("Open", true, Some(" open-room ")))
        .await
        .unwrap();
    let b = body_of(&rig.seen_matching("/createRoom").await);
    assert_eq!(
        (
            b["preset"].as_str(),
            b["visibility"].as_str(),
            b["room_alias_name"].as_str()
        ),
        (Some("public_chat"), Some("public"), Some("open-room"))
    );
    within(ops.create_group("Open", true, Some("  "))).await.unwrap();
    assert!(
        body_of(&rig.seen_matching("/createRoom").await)
            .get("room_alias_name")
            .is_none()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn create_group_errors_use_the_servers_words() {
    let rig = fresh().await;
    rig.route(
        "POST",
        r"/createRoom$",
        400,
        json!({"errcode": "M_ROOM_IN_USE", "error": "Room alias already taken"}),
    )
    .await;
    let ops = Ops::new(rig.client.clone());
    assert_eq!(
        within(ops.create_group("X", true, Some("a"))).await.unwrap_err(),
        "Room alias already taken"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn start_chat_creates_a_trusted_private_chat_and_records_it_in_m_direct() {
    let rig = fresh().await;
    rig.route("POST", r"/createRoom$", 200, json!({"room_id": "!dm-new:hs.test"}))
        .await;
    rig.route("PUT", r"/account_data/m.direct$", 200, json!({})).await;
    let ops = Ops::new(rig.client.clone());
    let id = within(ops.start_chat("@carol:hs.test")).await.unwrap();
    assert_eq!(id, "!dm-new:hs.test");
    let b = body_of(&rig.seen_matching("/createRoom").await);
    assert_eq!(b["is_direct"], true);
    assert_eq!(b["preset"], "trusted_private_chat");
    assert_eq!(b["invite"], json!(["@carol:hs.test"]));
    // m.direct: the whole map is written back with the new room appended to Carol's list.
    let put = rig.seen_matching("/account_data/m.direct").await;
    let m = body_of(&put);
    assert_eq!(m["@carol:hs.test"], json!(["!dm-new:hs.test"]));
    assert_eq!(
        m["@alice:hs.test"],
        json!(["!p-text:hs.test", "!gone:hs.test"]),
        "the existing entries survive"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn start_chat_reuses_an_existing_direct_room_the_client_knows() {
    let rig = fresh().await;
    let ops = Ops::new(rig.client.clone());
    // "!gone" is not known to the client, "!p-text" is: the first listed room that is known.
    let id = within(ops.start_chat("@alice:hs.test")).await.unwrap();
    assert_eq!(id, "!p-text:hs.test");
    assert!(rig.seen_matching("/createRoom").await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_m_direct_write_does_not_fail_the_chat() {
    let rig = fresh().await;
    rig.route("POST", r"/createRoom$", 200, json!({"room_id": "!dm2:hs.test"}))
        .await;
    rig.route(
        "PUT",
        r"/account_data/m.direct$",
        500,
        json!({"errcode": "M_UNKNOWN", "error": "no"}),
    )
    .await;
    let ops = Ops::new(rig.client.clone());
    assert_eq!(within(ops.start_chat("@dave:hs.test")).await.unwrap(), "!dm2:hs.test");
}

#[tokio::test(flavor = "multi_thread")]
async fn invite_posts_the_user_id_and_words_a_refusal_with_the_servers_text() {
    let rig = fresh().await;
    rig.route("POST", r"/rooms/[^/]+/invite$", 200, json!({})).await;
    let ops = Ops::new(rig.client.clone());
    within(ops.invite("!r001:hs.test", "@zed:hs.test")).await.unwrap();
    assert_eq!(
        body_of(&rig.seen_matching("/invite").await),
        json!({"user_id": "@zed:hs.test"})
    );
    assert_eq!(
        within(ops.invite("!r001:hs.test", "nobody")).await.unwrap_err(),
        "Enter an address like @user:server."
    );
    let rig = rig2_forbidden().await;
    let ops = Ops::new(rig.client.clone());
    let e = within(ops.invite("!r001:hs.test", "@zed:hs.test")).await.unwrap_err();
    assert_eq!(e, "You do not have permission to invite");
}

async fn rig2_forbidden() -> Rig {
    let rig = fresh().await;
    rig.route(
        "POST",
        r"/rooms/[^/]+/invite$",
        403,
        json!({"errcode": "M_FORBIDDEN", "error": "You do not have permission to invite"}),
    )
    .await;
    rig
}

#[tokio::test(flavor = "multi_thread")]
async fn leave_and_decline_post_leave() {
    let rig = fresh().await;
    rig.route("POST", r"/rooms/[^/]+/leave$", 200, json!({})).await;
    let ops = Ops::new(rig.client.clone());
    within(ops.leave("!r001:hs.test")).await.unwrap();
    within(ops.decline_invite("!inv-group:hs.test")).await.unwrap();
    let seen = rig.seen_matching("/leave").await;
    assert!(
        seen.iter().any(|s| s.path.contains("!r001:hs.test"))
            && seen.iter().any(|s| s.path.contains("!inv-group:hs.test")),
        "{seen:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn accept_joins_and_records_a_direct_invitation_in_m_direct() {
    let rig = fresh().await;
    rig.route(
        "POST",
        r"/rooms/[^/]+/join$",
        200,
        json!({"room_id": "!inv-dm:hs.test"}),
    )
    .await;
    // after a join the SDK loads the members of the room it joined
    rig.route("GET", r"/rooms/[^/]+/members", 200, json!({"chunk": []}))
        .await;
    rig.route("PUT", r"/account_data/m.direct$", 200, json!({})).await;
    let ops = Ops::new(rig.client.clone());
    within(ops.accept_invite("!inv-dm:hs.test", "@alice:hs.test", true))
        .await
        .unwrap();
    // matrix-sdk joins a known room id through `POST /rooms/{id}/join` (DEV-MXU-02).
    assert!(!rig.seen_matching("/rooms/!inv-dm:hs.test/join").await.is_empty());
    let m = body_of(&rig.seen_matching("/account_data/m.direct").await);
    assert_eq!(
        m["@alice:hs.test"],
        json!(["!p-text:hs.test", "!gone:hs.test", "!inv-dm:hs.test"])
    );
    // A group invitation is not recorded.
    let before = rig.seen_matching("/account_data/m.direct").await.len();
    within(ops.accept_invite("!inv-group:hs.test", "@alice:hs.test", false))
        .await
        .unwrap();
    assert_eq!(rig.seen_matching("/account_data/m.direct").await.len(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn join_words_the_three_refusals() {
    let rig = fresh().await;
    let ops = Ops::new(rig.client.clone());
    // MATRIX-89 correction (DEV-MXU-01): bad input says what is wrong.
    assert_eq!(
        within(ops.join("room:server")).await.unwrap_err(),
        "Enter an address like #room:server."
    );
    rig.route("POST", r"/join/", 403, json!({"errcode": "M_FORBIDDEN", "error": "no"}))
        .await;
    assert_eq!(
        within(ops.join("!abc:hs.test")).await.unwrap_err(),
        "You are not invited to that room, and it is not public."
    );
    let rig = fresh().await;
    rig.route("POST", r"/join/", 404, json!({"errcode": "M_NOT_FOUND", "error": "no"}))
        .await;
    let ops = Ops::new(rig.client.clone());
    assert_eq!(
        within(ops.join("!abc:hs.test")).await.unwrap_err(),
        "No such room \u{2014} a room id usually also needs the server to join through, e.g. !abc:example.org matrix.org."
    );
    let rig = fresh().await;
    rig.route(
        "POST",
        r"/join/",
        429,
        json!({"errcode": "M_LIMIT_EXCEEDED", "error": "slow", "retry_after_ms": 1}),
    )
    .await;
    let ops = Ops::new(rig.client.clone());
    assert_eq!(
        within(ops.join("!abc:hs.test")).await.unwrap_err(),
        "Too many attempts \u{2014} try again in a moment."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn join_sends_the_via_server_for_a_room_id() {
    let rig = fresh().await;
    rig.route("POST", r"/join/", 403, json!({"errcode": "M_FORBIDDEN", "error": "no"}))
        .await;
    let ops = Ops::new(rig.client.clone());
    let _ = within(ops.join("!abc:hs.test via.example.org")).await;
    let seen = rig.seen_matching("/join/").await;
    let q = &seen.last().unwrap().query;
    assert!(q.contains("via.example.org"), "{q}");
    assert!(seen.last().unwrap().path.contains("!abc:hs.test"));
}

#[tokio::test(flavor = "multi_thread")]
async fn directory_search_posts_limit_20_skips_the_term_and_falls_back_to_ids() {
    let rig = fresh().await;
    rig.route(
        "POST",
        r"/user_directory/search$",
        200,
        json!({"limited": false, "results": [
            {"user_id": "@alice:hs.test", "display_name": "Alice"},
            {"user_id": "@ali:hs.test"},
            {"user_id": "@x:hs.test", "display_name": "", "avatar_url": "mxc://hs.test/x"}
        ]}),
    )
    .await;
    let ops = Ops::new(rig.client.clone());
    let hits = within(ops.search_users("  @ali:hs.test ")).await.unwrap();
    assert_eq!(
        body_of(&rig.seen_matching("/user_directory/search").await),
        json!({"search_term": "@ali:hs.test", "limit": 20})
    );
    let ids: Vec<&str> = hits.iter().map(|h| h.user_id.as_str()).collect();
    assert_eq!(
        ids,
        ["@alice:hs.test", "@x:hs.test"],
        "the entry equal to the term is skipped"
    );
    assert_eq!(hits[1].display_name, "@x:hs.test");
    assert_eq!(hits[1].avatar_mxc.as_deref(), Some("mxc://hs.test/x"));
    // An empty term asks nothing.
    let n = rig.seen_matching("/user_directory/search").await.len();
    assert!(within(ops.search_users("   ")).await.unwrap().is_empty());
    assert_eq!(rig.seen_matching("/user_directory/search").await.len(), n);
}

#[tokio::test(flavor = "multi_thread")]
async fn profile_picture_sniffs_uploads_and_sets_the_avatar() {
    let rig = fresh().await;
    rig.route("PUT", r"/profile/[^/]+/avatar_url$", 200, json!({})).await;
    let ops = Ops::new(rig.client.clone());
    assert_eq!(
        within(ops.set_avatar(b"not a picture".to_vec())).await.unwrap_err(),
        "That file is not a PNG, JPEG or GIF."
    );
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    png.extend_from_slice(&[
        0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 4, 0, 0, 0, 4, 8, 6, 0, 0, 0,
    ]);
    let mxc = within(ops.set_avatar(png.clone())).await.unwrap();
    assert_eq!(mxc, "mxc://hs.test/uploaded");
    let put = rig.seen_matching("/avatar_url").await;
    assert_eq!(body_of(&put), json!({"avatar_url": "mxc://hs.test/uploaded"}));
    let up = rig.seen_matching("/media/v3/upload").await;
    assert_eq!(up.last().unwrap().content_type.as_deref(), Some("image/png"));
    // Too big.
    let mut big = png;
    big.resize(16 * 1024 * 1024 + 1, 0);
    assert_eq!(
        within(ops.set_avatar(big)).await.unwrap_err(),
        "That picture is too big (limit 16 MB)."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn profile_picture_too_large_for_the_homeserver() {
    let f = fixture("rooms.json");
    let rig = Rig::from_sync_with(
        &f["sync"],
        "@me:hs.test",
        Some((413, json!({"errcode": "M_TOO_LARGE", "error": "big"}))),
    )
    .await;
    let ops = Ops::new(rig.client.clone());
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    png.extend_from_slice(&[
        0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 4, 0, 0, 0, 4, 8, 6, 0, 0, 0,
    ]);
    assert_eq!(
        within(ops.set_avatar(png)).await.unwrap_err(),
        "The homeserver rejected that picture as too large."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn members_are_a_sorted_snapshot_of_joined_and_invited() {
    let rig = fresh().await;
    let ev = |id: &str, name: &str, m: &str| {
        json!({"type": "m.room.member", "state_key": id, "sender": id, "event_id": format!("$m{id}"), "origin_server_ts": 1, "room_id": "!r001:hs.test",
               "content": {"membership": m, "displayname": name}})
    };
    rig.route(
        "GET",
        r"/rooms/[^/]+/members",
        200,
        json!({"chunk": [ev("@zed:hs.test", "Zed", "join"), ev("@bob:hs.test", "Bob", "invite"), ev("@amy:hs.test", "amy", "join")]}),
    )
    .await;
    let ops = Ops::new(rig.client.clone());
    let list = within(ops.members("!r001:hs.test")).await.unwrap();
    let got: Vec<(&str, bool)> = list.iter().map(|m| (m.user_id.as_str(), m.invited)).collect();
    // joined first (the sync's own members included), invited after; by name inside each group
    assert!(
        got.iter().position(|(_, inv)| *inv).unwrap() >= got.iter().filter(|(_, inv)| !inv).count(),
        "{got:?}"
    );
    assert!(
        got.contains(&("@bob:hs.test", true)) && got.contains(&("@amy:hs.test", false)),
        "{got:?}"
    );
    let amy = got.iter().position(|(u, _)| *u == "@amy:hs.test").unwrap();
    let zed = got.iter().position(|(u, _)| *u == "@zed:hs.test").unwrap();
    assert!(amy < zed);
}

#[tokio::test(flavor = "multi_thread")]
async fn room_meta_is_none_for_an_unknown_room() {
    let rig = fresh().await;
    let ops = Ops::new(rig.client.clone());
    assert!(ops.room_meta("!nowhere:hs.test").is_none());
    assert!(ops.room_meta("!r001:hs.test").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn create_group_refuses_an_empty_name_without_a_request() {
    let rig = fresh().await;
    let ops = Ops::new(rig.client.clone());
    assert_eq!(
        within(ops.create_group("   ", false, None)).await.unwrap_err(),
        "Name is required."
    );
    assert!(rig.seen_matching("/createRoom").await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn open_dm_uses_m_direct_first() {
    let rig = fresh().await;
    let ops = Ops::new(rig.client.clone());
    assert_eq!(within(ops.open_dm("@alice:hs.test")).await.unwrap(), "!p-text:hs.test");
    assert!(rig.seen_matching("/createRoom").await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn open_dm_finds_a_room_of_two_by_membership() {
    let rig = fresh().await;
    let ops = Ops::new(rig.client.clone());
    // `@_u` is in no `m.direct` list; three joined rooms hold just the two of us. Rooms where the
    // summary or the loaded members say more than two never count (r090: one more invited).
    let id = within(ops.open_dm("@_u:hs.test")).await.unwrap();
    assert!(
        ["!r043:hs.test", "!r070:hs.test", "!r123:hs.test"].contains(&id.as_str()),
        "{id}"
    );
    assert!(rig.seen_matching("/createRoom").await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn open_dm_creates_a_chat_with_a_stranger_and_refuses_a_bad_address() {
    let rig = fresh().await;
    rig.route("POST", r"/createRoom$", 200, json!({"room_id": "!fresh:hs.test"}))
        .await;
    rig.route("PUT", r"/account_data/m.direct$", 200, json!({})).await;
    let ops = Ops::new(rig.client.clone());
    assert_eq!(
        within(ops.open_dm("@stranger:far.away")).await.unwrap(),
        "!fresh:hs.test"
    );
    let b = body_of(&rig.seen_matching("/createRoom").await);
    assert_eq!(b["invite"], json!(["@stranger:far.away"]));
    assert_eq!(b["is_direct"], true);
    assert_eq!(
        within(ops.open_dm("stranger")).await.unwrap_err(),
        "Enter an address like @user:server."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn room_meta_reads_topic_and_history_visibility() {
    let f = fixture("rooms.json");
    let mut sync = f["sync"].clone();
    let state = |t: &str, content: Value| {
        json!({"type": t, "state_key": "", "sender": "@me:hs.test", "event_id": format!("${t}"),
               "origin_server_ts": 1, "content": content})
    };
    let events = sync["rooms"]["join"]["!r003:hs.test"]["state"]["events"]
        .as_array_mut()
        .expect("state events");
    events.push(state("m.room.topic", json!({"topic": "Line one\nline two"})));
    events.push(state(
        "m.room.history_visibility",
        json!({"history_visibility": "joined"}),
    ));
    let rig = Rig::from_sync(&sync, "@me:hs.test").await;
    let ops = Ops::new(rig.client.clone());
    let m = ops.room_meta("!r003:hs.test").expect("known");
    assert_eq!(m.topic.as_deref(), Some("Line one\nline two"));
    assert_eq!(m.history, Some(History::Joined));
    // A room that never set either.
    let m = ops.room_meta("!r001:hs.test").expect("known");
    assert_eq!(m.history, None);
}
