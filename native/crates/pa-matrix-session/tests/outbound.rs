//! MATRIX-35: a message in an encrypted room is encrypted automatically and its room key goes to
//! EVERY device of the recipients, including one nobody has verified (the TypeScript client sets
//! `globalBlacklistUnverifiedDevices = false` and the device-based strategy). The recipient here
//! owns a single device that is not cross-signed and not trusted; the key must still be shared.
#![allow(missing_docs)]

mod common;
mod fakehs;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use fakehs::FakeHs;
use matrix_sdk::encryption::vodozemac::olm::Account;
use matrix_sdk::ruma::events::room::member::MembershipState;
use matrix_sdk::ruma::events::room::message::RoomMessageEventContent;
use matrix_sdk::ruma::{
    CanonicalJsonValue, canonical_json::to_canonical_value, device_id, event_id, room_id, user_id,
};
use matrix_sdk::test_utils::mocks::{LoginResponseTemplate200, MatrixMockServer};
use matrix_sdk::test_utils::wiremock::matchers::{method, path_regex};
use matrix_sdk::test_utils::wiremock::{Mock, Request, ResponseTemplate};
use matrix_sdk_test::{JoinedRoomBuilder, SyncResponseBuilder, event_factory::EventFactory};
use pa_matrix_session::{ConnStatus, LoginRequest, MatrixSession, SessionSignal};
use serde_json::{Value, json};

fn canonical(v: &Value) -> String {
    let c: CanonicalJsonValue = to_canonical_value(v).unwrap();
    c.to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn matrix_35_the_room_key_is_shared_with_an_unverified_device() {
    let server = MatrixMockServer::new().await;
    server.mock_get_login_types().ok().mount().await;
    server
        .mock_login()
        .ok_with(LoginResponseTemplate200::new(
            "tok",
            device_id!("DEVALICE"),
            user_id!("@alice:localhost"),
        ))
        .mount()
        .await;
    server.mock_versions().ok().mount().await;

    // Bob: one device, self-signed only (no cross-signing identity), and one one-time key.
    let mut bob = Account::new();
    bob.generate_one_time_keys(1);
    let otk = bob.one_time_keys().values().next().unwrap().to_base64();
    let ids = bob.identity_keys();
    let mut dk = json!({
        "user_id": "@bob:localhost",
        "device_id": "BOBDEV",
        "algorithms": ["m.olm.v1.curve25519-aes-sha2", "m.megolm.v1.aes-sha2"],
        "keys": {
            "curve25519:BOBDEV": ids.curve25519.to_base64(),
            "ed25519:BOBDEV": ids.ed25519.to_base64(),
        },
    });
    let sig = bob.sign(canonical(&dk)).to_base64();
    dk["signatures"] = json!({"@bob:localhost": {"ed25519:BOBDEV": sig}});
    let mut otk_obj = json!({"key": otk});
    let sig = bob.sign(canonical(&otk_obj)).to_base64();
    otk_obj["signatures"] = json!({"@bob:localhost": {"ed25519:BOBDEV": sig}});

    let hs = FakeHs::default();
    hs.mount(&server, "@alice:localhost").await;
    {
        let mut g = hs.lock();
        g.other_devices
            .entry("@bob:localhost".into())
            .or_default()
            .insert("BOBDEV".into(), dk);
        g.claimable
            .entry("@bob:localhost".into())
            .or_default()
            .insert("BOBDEV".into(), otk_obj);
    }

    let sync = SyncScript::default();
    sync.mount(&server).await;

    // Everything that reaches the homeserver as a to-device message.
    let to_device: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let seen = to_device.clone();
    Mock::given(method("PUT"))
        .and(path_regex(r"^/_matrix/client/v3/sendToDevice/.*/.*"))
        .respond_with(move |req: &Request| {
            seen.lock().unwrap().push((
                req.url.path().to_owned(),
                serde_json::from_slice(&req.body).unwrap_or(Value::Null),
            ));
            ResponseTemplate::new(200).set_body_json(json!({}))
        })
        .mount(server.server())
        .await;
    server
        .mock_room_send()
        .ok(event_id!("$sent:localhost"))
        .mount()
        .await;

    let room = room_id!("!enc:localhost");
    let alice = user_id!("@alice:localhost");
    let bob_id = user_id!("@bob:localhost");
    let f = EventFactory::new().room(room).sender(alice);
    let join = |u: &matrix_sdk::ruma::UserId| {
        f.member(u.to_owned())
            .sender(u)
            .membership(MembershipState::Join)
    };
    server
        .mock_get_members()
        .ok(vec![join(alice).into_raw(), join(bob_id).into_raw()])
        .mount()
        .await;
    let mut b = SyncResponseBuilder::new();
    b.add_joined_room(
        JoinedRoomBuilder::new(room)
            .add_state_event(f.room_encryption())
            .add_state_event(join(alice))
            .add_state_event(join(bob_id)),
    );
    sync.push(b.build_json_sync_response());

    let rig = Rig::new("outbound-unverified");
    let (h, mut rx) = MatrixSession::start("pa-alice", rig.paths(), &http(), rig.services());
    h.set_backoff_for_tests(Some(Duration::from_millis(30)));
    until(&mut rx, "SignedOut", |s| {
        matches!(s, SessionSignal::SignedOut)
    })
    .await;
    h.login(LoginRequest {
        homeserver: server.uri(),
        user: "alice".into(),
        password: "pw".into(),
    })
    .await
    .unwrap();
    until(&mut rx, "Connected", |s| {
        matches!(
            s,
            SessionSignal::Connection {
                status: ConnStatus::Connected,
                ..
            }
        )
    })
    .await;

    let client = h.client().expect("client");
    wait_for("the encrypted room", 20, || {
        client.sdk().get_room(room).is_some()
    })
    .await;
    let joined = client.sdk().get_room(room).unwrap();
    joined
        .send(RoomMessageEventContent::text_plain("hello bob"))
        .await
        .expect("an encrypted send succeeds with an unverified recipient device");

    let sent = to_device.lock().unwrap().clone();
    let key_share = sent
        .iter()
        .find(|(path, body)| {
            path.contains("m.room.encrypted")
                && body["messages"]["@bob:localhost"]["BOBDEV"].is_object()
        })
        .unwrap_or_else(|| panic!("no room key went to bob's unverified device: {sent:?}"));
    let content = &key_share.1["messages"]["@bob:localhost"]["BOBDEV"];
    assert_eq!(content["algorithm"], "m.olm.v1.curve25519-aes-sha2");
    assert!(
        content["ciphertext"][ids.curve25519.to_base64()]["body"].is_string(),
        "the key is olm-encrypted for bob's device key: {content}"
    );
    assert!(hs.lock().requests.iter().any(|r| r == "POST keys/claim"));
    h.shutdown().await;
}
