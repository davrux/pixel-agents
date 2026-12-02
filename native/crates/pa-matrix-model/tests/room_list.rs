//! The room list over matrix-sdk against `store.rooms()` of the TypeScript client for the same
//! recorded `/sync` (`fixtures/matrix/rooms.json`): which rooms, names, preview text, badge, order,
//! direct-chat test, encryption, invitations and avatars (MATRIX-36..45).
#![allow(missing_docs)]

mod common;

use common::{Rig, expect_str, fixture};
use pa_matrix_model::{CountsHub, Membership, RoomList};
use pa_matrix_session::ServerFeatures;
use serde_json::Value;

#[tokio::test(flavor = "multi_thread")]
async fn the_room_list_equals_the_typescript_store() {
    let f = fixture("rooms.json");
    let rig = Rig::from_sync(&f["sync"], "@me:hs.test").await;
    // The server's thread counts come from the counters-only `/sync` (matrix-sdk 0.20 drops them from
    // the SDK's own, DEV-MXM-05); the mock answers it with the recorded body.
    let hub = CountsHub::new(ServerFeatures {
        threads: true,
        thread_list: true,
        thread_forward_pagination: true,
    });
    hub.refresh(rig.client.sdk(), &[])
        .await
        .expect("thread counts");
    let rows = RoomList::snapshot_with(&rig.client, &hub).await;
    let want = f["rooms"].as_array().unwrap();
    let case = |id: &str| {
        f["caseIds"]
            .get(id)
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_owned()
    };
    // Same rooms in the same order.
    let got_ids: Vec<&str> = rows.iter().map(|r| r.room_id.as_str()).collect();
    let want_ids: Vec<&str> = want.iter().map(|r| r["roomId"].as_str().unwrap()).collect();
    assert_eq!(rows.len(), want.len(), "room count");
    let mut mismatches = Vec::new();
    for (g, w) in rows.iter().zip(want) {
        let label = case(&g.room_id);
        let mut check = |what: &str, a: String, b: String| {
            if a != b {
                mismatches.push(format!("{label}: {what}: native {a:?} != ts {b:?}"));
            }
        };
        check(
            "room id",
            g.room_id.clone(),
            w["roomId"].as_str().unwrap().to_owned(),
        );
        // The departed members of an empty room come in the store's order, not in the order their events
        // arrived (DEV-MXM-10): the set of names is compared there.
        let ts_name = w["name"].as_str().unwrap();
        let same_set = |a: &str, b: &str| {
            let split = |s: &str| {
                let mut v: Vec<String> = s
                    .trim_start_matches("Empty room (was ")
                    .trim_end_matches(')')
                    .split(" and ")
                    .map(str::to_owned)
                    .collect();
                v.sort();
                v
            };
            let others = |s: &str| {
                s.strip_suffix(" others)")
                    .and_then(|r| r.rsplit_once(" and "))
                    .map(|(_, n)| n.to_owned())
            };
            a.starts_with("Empty room (was ")
                && b.starts_with("Empty room (was ")
                && if others(a).is_some() {
                    others(a) == others(b)
                } else {
                    split(a) == split(b)
                }
        };
        let name = if same_set(&g.name, ts_name) {
            ts_name.to_owned()
        } else {
            g.name.clone()
        };
        check("name", name, ts_name.to_owned());
        check(
            "membership",
            format!("{:?}", g.membership),
            if w["membership"] == "invite" {
                "Invite".into()
            } else {
                "Join".into()
            },
        );
        check(
            "is_dm",
            g.is_dm.to_string(),
            w["isDirect"].as_bool().unwrap().to_string(),
        );
        check(
            "encrypted",
            g.encrypted.to_string(),
            w["encrypted"].as_bool().unwrap().to_string(),
        );
        check(
            "joined",
            g.joined_count.to_string(),
            w["joinedCount"].to_string(),
        );
        check(
            "invited",
            g.invited_count.to_string(),
            w["invitedCount"].to_string(),
        );
        // The whole badge, threads included, against the TypeScript's sum: the rooms of the fixture
        // are encrypted without keys (nothing decrypted, so nothing recounted) or plain.
        check("unread", g.unread.to_string(), w["unread"].to_string());
        check(
            "highlight",
            g.highlight.to_string(),
            w["highlight"].to_string(),
        );
        check("last_ts", g.last_ts.to_string(), w["lastTs"].to_string());
        check("preview", g.preview.clone(), expect_str(w, "preview"));
        check(
            "inviter id",
            g.inviter_id.clone(),
            w["inviterId"].as_str().unwrap().to_owned(),
        );
        check(
            "inviter name",
            g.inviter_name.clone(),
            w["inviterName"].as_str().unwrap().to_owned(),
        );
        check(
            "invite is direct",
            g.invite_is_direct.to_string(),
            w["inviteIsDirect"].as_bool().unwrap().to_string(),
        );
        check(
            "avatar",
            format!("{:?}", g.avatar_mxc),
            format!("{:?}", w["avatarMxc"].as_str().map(str::to_owned)),
        );
        assert_eq!(g.is_invite, g.membership == Membership::Invite);
    }
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert_eq!(
        got_ids, want_ids,
        "order (unread first, newest first, ties by id)"
    );
}
