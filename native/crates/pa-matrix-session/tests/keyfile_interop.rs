//! MATRIX-28 / MATRIX-29 interoperability: the room-key file this crate writes decrypts with the
//! TypeScript client's codec (`client/src/matrix/keyfile.ts`, byte-compatible with Element, run
//! under Node) and a file that codec writes imports here — both with a fixture passphrase and
//! with a real Megolm session, not a placeholder. The other half of the acceptance (Element
//! against a real homeserver) is a CI job and is not claimed by this test.
//!
//! Needs `node` and `server/node_modules` (tsx); without them the test says so and returns, so a
//! checkout without the TypeScript tree still builds. CI has both.
#![allow(missing_docs, clippy::print_stderr)] // a skipped test says so on stderr

mod common;

use std::time::Duration;

use common::*;
use matrix_sdk::encryption::vodozemac::{Curve25519PublicKey, megolm};
use matrix_sdk::ruma::{device_id, user_id};
use matrix_sdk::test_utils::mocks::{LoginResponseTemplate200, MatrixMockServer};
use pa_matrix_session::{
    ConnStatus, ImportOutcome, LoginRequest, MatrixError, MatrixSession, SessionHandle,
    SessionSignal,
};

async fn signed_in(rig: &Rig, name: &str) -> (MatrixMockServer, SessionHandle) {
    let server = MatrixMockServer::new().await;
    server.mock_get_login_types().ok().mount().await;
    server
        .mock_login()
        .ok_with(LoginResponseTemplate200::new(
            "tok",
            device_id!("DEVK"),
            user_id!("@alice:localhost"),
        ))
        .mount()
        .await;
    server.mock_versions().ok().mount().await;
    server.mock_sync().ok(|_| {}).mount().await;
    let (h, mut rx) = MatrixSession::start(name, rig.paths(), &http(), rig.services());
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
    (server, h)
}

/// One valid exported Megolm session in the JSON the key file carries.
fn exported_session_json(room: &str) -> (String, String) {
    let outbound = megolm::GroupSession::new(megolm::SessionConfig::version_1());
    let inbound = megolm::InboundGroupSession::new(
        &outbound.session_key(),
        megolm::SessionConfig::version_1(),
    );
    let session_id = inbound.session_id();
    let key = serde_json::json!([{
        "algorithm": "m.megolm.v1.aes-sha2",
        "room_id": room,
        "sender_key": Curve25519PublicKey::from_bytes([7u8; 32]).to_base64(),
        "session_id": session_id,
        "session_key": inbound.export_at_first_known_index().to_base64(),
        "sender_claimed_keys": { "ed25519": matrix_sdk::encryption::vodozemac::Ed25519SecretKey::new().public_key().to_base64() },
        "forwarding_curve25519_key_chain": [],
    }]);
    (key.to_string(), session_id)
}

#[tokio::test(flavor = "multi_thread")]
async fn matrix_28_29_a_key_file_round_trips_between_this_crate_and_the_typescript_codec() {
    if !node_ready() {
        return;
    }
    let scratch = std::env::temp_dir().join(format!("pa-mxs-interop-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    let room = "!interop:localhost";
    let (plain, session_id) = exported_session_json(room);
    let plain_path = scratch.join("plain.json");
    std::fs::write(&plain_path, &plain).unwrap();

    // TypeScript writes, native imports (a real session, a passphrase with non-ASCII).
    let pass_in = "ü€ fixture passphrase";
    let from_ts = ts(&["encrypt", plain_path.to_str().unwrap(), pass_in, "1000"]).await;
    let rig_a = Rig::new("interop-a");
    let (_srv_a, a) = signed_in(&rig_a, "pa-alice").await;
    let wrong = a
        .import_keys(from_ts.as_bytes(), "not the passphrase")
        .await
        .unwrap_err();
    assert!(
        matches!(&wrong, MatrixError::KeyFile(e) if e.kind == pa_matrix_session::keyfile::KeyFileErrorKind::BadPassphrase),
        "{wrong:?}"
    );
    assert_eq!(wrong.to_string(), "That passphrase didn't open the file.");
    match a.import_keys(from_ts.as_bytes(), pass_in).await.unwrap() {
        ImportOutcome::Imported(r) => assert_eq!((r.imported, r.total), (1, 1), "{r:?}"),
        other => panic!("expected an import, got {other:?}"),
    }

    // Native writes, TypeScript reads: the fixture passphrase of keyfile.json, 500 000 rounds.
    let exported = a.export_keys("fixture passphrase").await.unwrap();
    let text = String::from_utf8(exported).unwrap();
    assert!(
        text.starts_with("-----BEGIN MEGOLM SESSION DATA-----\n")
            && text.ends_with("\n-----END MEGOLM SESSION DATA-----")
    );
    assert!(
        text.lines()
            .skip(1)
            .take(text.lines().count() - 2)
            .all(|l| l.len() <= 64),
        "wrapped at 64 columns"
    );
    assert!(
        !text.ends_with('\n'),
        "no trailing newline, as the TypeScript writes it"
    );
    let out_path = scratch.join("native-export.txt");
    std::fs::write(&out_path, &text).unwrap();
    let decrypted = ts(&["decrypt", out_path.to_str().unwrap(), "fixture passphrase"]).await;
    let keys: serde_json::Value =
        serde_json::from_str(&decrypted).expect("the TypeScript read valid JSON");
    let keys = keys.as_array().expect("an array of keys");
    let ours = keys
        .iter()
        .find(|k| k["session_id"] == session_id.as_str())
        .expect("the session we imported is exported");
    assert_eq!(ours["room_id"], room);
    assert_eq!(ours["algorithm"], "m.megolm.v1.aes-sha2");
    let mut rounds = [0u8; 4];
    {
        use base64::Engine as _;
        let body: String = text
            .lines()
            .skip(1)
            .take(text.lines().count() - 2)
            .collect();
        let raw = base64::engine::general_purpose::STANDARD
            .decode(body)
            .unwrap();
        assert_eq!(raw[0], 1, "version byte");
        rounds.copy_from_slice(&raw[33..37]);
    }
    assert_eq!(
        u32::from_be_bytes(rounds),
        500_000,
        "the rounds Element writes"
    );

    // And the file this crate wrote imports into a second, empty store (the other direction of
    // the same round trip), counted.
    let rig_b = Rig::new("interop-b");
    let (_srv_b, b) = signed_in(&rig_b, "pa-alice").await;
    match b
        .import_keys(text.as_bytes(), "fixture passphrase")
        .await
        .unwrap()
    {
        ImportOutcome::Imported(r) => assert!(r.imported >= 1 && r.total >= 1, "{r:?}"),
        other => panic!("expected an import, got {other:?}"),
    }
    a.shutdown().await;
    b.shutdown().await;
    let _ = std::fs::remove_dir_all(&scratch);
}
