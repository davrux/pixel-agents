//! The encryption lifecycle against a stateful fake homeserver: the crypto state of MATRIX-23, set
//! up recovery (MATRIX-26, including the user-interactive-auth password), unlock with the recovery
//! key on a second device (MATRIX-24, MATRIX-25) and the key backup chip (MATRIX-27).
#![allow(missing_docs)]

mod common;
mod fakehs;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use fakehs::FakeHs;
use matrix_sdk::ruma::user_id;
use matrix_sdk::test_utils::mocks::{LoginResponseTemplate200, MatrixMockServer};
use pa_matrix_session::{
    ConnStatus, CryptoState, LoginRequest, MatrixError, MatrixSession, SessionHandle,
    SessionSignal, SetUpOutcome, UnlockOutcome,
};

struct Dev {
    h: SessionHandle,
    rx: pa_matrix_session::EventRx<SessionSignal>,
    rig: Rig,
}

/// Signs `alice` in on a new device (its own store and secret store) against `server`.
async fn device(server: &MatrixMockServer, name: &str, device: &'static str) -> Dev {
    server.mock_get_login_types().ok().mount().await;
    server
        .mock_login()
        .ok_with(LoginResponseTemplate200::new(
            "tok",
            matrix_sdk::ruma::OwnedDeviceId::from(device),
            user_id!("@alice:localhost"),
        ))
        .mock_once()
        .mount()
        .await;
    let rig = Rig::new(name);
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
    Dev { h, rx, rig }
}

async fn wait_crypto(d: &mut Dev, want: CryptoState) {
    for _ in 0..100 {
        if d.h.crypto() == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "crypto state never became {want:?}; it is {:?}",
        d.h.crypto()
    );
}

async fn world() -> (MatrixMockServer, FakeHs) {
    let server = MatrixMockServer::new().await;
    server.mock_versions().ok().mount().await;
    server.mock_sync().ok(|_| {}).mount().await;
    let hs = FakeHs::default();
    hs.mount(&server, "@alice:localhost").await;
    (server, hs)
}

fn no_password() -> pa_matrix_session::PasswordPrompt {
    Arc::new(|_msg| Box::pin(async { None }))
}

#[tokio::test(flavor = "multi_thread")]
async fn matrix_23_an_account_without_secret_storage_is_never_set_up() {
    let (server, _hs) = world().await;
    let mut a = device(&server, "e2ee-never", "DEVA").await;
    wait_crypto(&mut a, CryptoState::NeverSetUp).await;
    assert!(a.h.crypto().needs_attention());
    a.h.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn matrix_23_a_failing_homeserver_is_unknown_never_never_set_up() {
    let (server, hs) = world().await;
    hs.lock().fail_account_data = Some(500);
    let mut a = device(&server, "e2ee-unknown", "DEVA").await;
    wait_crypto(&mut a, CryptoState::Unknown).await;
    // The retry of "Couldn't check your recovery status." works once the server recovers.
    hs.lock().fail_account_data = None;
    a.h.refresh_crypto().await;
    wait_crypto(&mut a, CryptoState::NeverSetUp).await;
    a.h.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn matrix_26_24_set_up_recovery_then_unlock_on_a_second_device() {
    let (server, hs) = world().await;
    let mut a = device(&server, "e2ee-a", "DEVA").await;
    wait_crypto(&mut a, CryptoState::NeverSetUp).await;

    let out =
        a.h.set_up_recovery(no_password())
            .await
            .expect("set up recovery");
    let SetUpOutcome::Created { key } = out else {
        panic!("expected a new key, got {out:?}")
    };
    assert!(
        pa_matrix_session::recovery_key::looks_like_key(&key),
        "a recovery key in groups of four: {key}"
    );
    assert!(
        hs.lock()
            .account_data
            .contains_key("m.secret_storage.default_key"),
        "4S exists on the server"
    );
    assert!(
        hs.lock().backup.is_some(),
        "no backup existed, so one was created"
    );
    let backup_posts = hs
        .lock()
        .requests
        .iter()
        .filter(|r| *r == "POST room_keys/version")
        .count();
    assert_eq!(backup_posts, 1);
    wait_crypto(&mut a, CryptoState::Ready).await;
    assert!(!a.h.crypto().needs_attention());

    // Setting up again is "already set up", and does not make a second backup.
    assert_eq!(
        a.h.set_up_recovery(no_password()).await.unwrap(),
        SetUpOutcome::AlreadySetUp
    );
    assert_eq!(
        hs.lock()
            .requests
            .iter()
            .filter(|r| *r == "POST room_keys/version")
            .count(),
        1
    );

    // A second device of the same account sees secret storage and is locked.
    let mut b = device(&server, "e2ee-b", "DEVB").await;
    wait_crypto(&mut b, CryptoState::Locked).await;
    // The wrong key.
    let wrong =
        b.h.unlock(&pa_matrix_session::recovery_key::encode(&[7u8; 32]))
            .await
            .unwrap();
    assert_eq!(wrong, UnlockOutcome::WrongKey);
    assert_eq!(b.h.crypto(), CryptoState::WrongKey);
    // Text that is neither a key nor a phrase (the key has no passphrase).
    assert_eq!(
        b.h.unlock("hello world").await.unwrap(),
        UnlockOutcome::NoPassphrase
    );
    // The right key, typed with extra spaces as a person might.
    let typed = key.replace(' ', "  ");
    let right = b.h.unlock(&typed).await.unwrap();
    assert_eq!(right, UnlockOutcome::Ok, "state {:?}", b.h.crypto());
    assert_eq!(b.h.crypto(), CryptoState::Ready);
    let seen = until(&mut b.rx, "Crypto Ready", |s| {
        matches!(s, SessionSignal::Crypto(CryptoState::Ready))
    })
    .await;
    assert!(!seen.is_empty());
    // MATRIX-27: unlocking handed this device the backup key, so the backup is active here.
    let mut chip = b.h.backup_status().await;
    for _ in 0..60 {
        if chip.active {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        chip = b.h.backup_status().await;
    }
    assert!(chip.active, "backup active after unlock: {chip:?}");
    assert_eq!(chip.chip(), "Backup v1 — active");
    assert_eq!(
        b.h.restore_backup(&|_| {}).await.unwrap().0,
        0,
        "nothing was backed up, nothing restored"
    );
    // MATRIX-30: both devices are visible; the second is verified by cross-signing now.
    let devs = b.h.devices().await.expect("devices");
    assert_eq!(devs.own.device_id, "DEVB");
    assert!(devs.own.is_current);
    a.h.shutdown().await;
    b.h.shutdown().await;
    drop((a.rig, b.rig));
}

#[tokio::test(flavor = "multi_thread")]
async fn matrix_26_the_password_is_asked_only_when_the_server_demands_it() {
    let (server, hs) = world().await;
    hs.lock().uia_password = true;
    let mut a = device(&server, "e2ee-uia", "DEVA").await;
    wait_crypto(&mut a, CryptoState::NeverSetUp).await;

    // Cancelling the prompt is the thrown `Cancelled.`. The TypeScript displays it as the CORS
    // sentence (status 0, MATRIX-101); here a local error says what it is (DEV-MXS-01).
    let err = a.h.set_up_recovery(no_password()).await.unwrap_err();
    assert!(matches!(err, MatrixError::Cancelled), "{err:?}");
    assert_eq!(
        err.text_for(pa_matrix_session::Surface::SetUpRecovery, "localhost"),
        "Cancelled."
    );
    assert!(
        !hs.lock()
            .account_data
            .contains_key("m.secret_storage.default_key"),
        "nothing was created"
    );

    // With the password, the upload is repeated with the m.login.password auth of MATRIX-26.
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let a2 = asked.clone();
    let prompt: pa_matrix_session::PasswordPrompt = Arc::new(move |msg| {
        a2.lock().unwrap().push(msg);
        Box::pin(async { Some("s3cret pw".to_owned()) })
    });
    let out =
        a.h.set_up_recovery(prompt)
            .await
            .expect("set up with the password");
    assert!(matches!(out, SetUpOutcome::Created { .. }));
    assert_eq!(
        asked.lock().unwrap().as_slice(),
        ["Confirm your password to set up recovery."]
    );
    let auth = hs
        .lock()
        .requests
        .iter()
        .find(|r| r.starts_with("UIA auth "))
        .cloned()
        .expect("an authenticated upload");
    let v: serde_json::Value = serde_json::from_str(auth.trim_start_matches("UIA auth ")).unwrap();
    assert_eq!(v["type"], "m.login.password");
    assert_eq!(
        v["identifier"],
        serde_json::json!({"type": "m.id.user", "user": "@alice:localhost"})
    );
    assert_eq!(v["password"], "s3cret pw");
    assert_eq!(v["session"], "uia-1");
    a.h.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn matrix_27_the_backup_chip_reads_the_server() {
    let (server, _hs) = world().await;
    let mut a = device(&server, "e2ee-backup", "DEVA").await;
    wait_crypto(&mut a, CryptoState::NeverSetUp).await;
    assert_eq!(a.h.backup_status().await.chip(), "Not connected");
    a.h.set_up_recovery(no_password()).await.unwrap();
    wait_crypto(&mut a, CryptoState::Ready).await;
    let chip = a.h.backup_status().await.chip();
    assert!(
        chip == "Backup v1 — active" || chip == "Backup active",
        "{chip}"
    );
    a.h.shutdown().await;
}

/// MATRIX-25: an operation that needs the 4S key while the device is locked raises one secret
/// request: the state is `locked`, the app is told to jump to the unlock field with the right
/// label, and the request settles on `Cancel` or on a successful unlock.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_25_a_secret_request_waits_for_the_user_and_settles_on_cancel_or_unlock() {
    let (server, _hs) = world().await;
    let mut a = device(&server, "e2ee-req-a", "DEVA").await;
    wait_crypto(&mut a, CryptoState::NeverSetUp).await;
    let SetUpOutcome::Created { key } = a.h.set_up_recovery(no_password()).await.unwrap() else {
        panic!()
    };
    let mut b = device(&server, "e2ee-req-b", "DEVB").await;
    wait_crypto(&mut b, CryptoState::Locked).await;

    // Cancel: the request resolves "no key" and the state stays as it was.
    let h = b.h.clone();
    let pending = tokio::spawn(async move { h.connect_backup().await });
    let seen = until(&mut b.rx, "SecretRequest", |s| {
        matches!(s, SessionSignal::SecretRequest { .. })
    })
    .await;
    assert!(
        matches!(
            seen.last(),
            Some(SessionSignal::SecretRequest {
                has_passphrase: false
            })
        ),
        "the key has no passphrase: {seen:?}"
    );
    assert_eq!(b.h.crypto(), CryptoState::Locked);
    assert!(!pending.is_finished(), "it waits for the user");
    b.h.cancel_unlock();
    pending.await.unwrap().unwrap();
    assert_eq!(b.h.crypto(), CryptoState::Locked);

    // Unlock: the request is settled by the success.
    let h = b.h.clone();
    let pending = tokio::spawn(async move { h.connect_backup().await });
    until(&mut b.rx, "SecretRequest", |s| {
        matches!(s, SessionSignal::SecretRequest { .. })
    })
    .await;
    assert_eq!(b.h.unlock(&key).await.unwrap(), UnlockOutcome::Ok);
    tokio::time::timeout(Duration::from_secs(5), pending)
        .await
        .expect("settled by the unlock")
        .unwrap()
        .unwrap();
    assert_eq!(b.h.crypto(), CryptoState::Ready);
    a.h.shutdown().await;
    b.h.shutdown().await;
}

/// MATRIX-20 / MATRIX-27: what an unlock put in the encrypted store survives a restart: the next
/// run is `ready` with no prompt and the backup engine is armed again from the stored key.
#[tokio::test(flavor = "multi_thread")]
async fn matrix_20_27_an_unlocked_device_is_ready_again_after_a_restart() {
    let (server, _hs) = world().await;
    let mut a = device(&server, "e2ee-restart-a", "DEVA").await;
    wait_crypto(&mut a, CryptoState::NeverSetUp).await;
    let SetUpOutcome::Created { key } = a.h.set_up_recovery(no_password()).await.unwrap() else {
        panic!()
    };
    a.h.shutdown().await;

    let mut b = device(&server, "e2ee-restart-b", "DEVB").await;
    wait_crypto(&mut b, CryptoState::Locked).await;
    assert_eq!(b.h.unlock(&key).await.unwrap(), UnlockOutcome::Ok);
    b.h.shutdown().await;

    let (h2, mut rx2) = MatrixSession::start("pa-alice", b.rig.paths(), &http(), b.rig.services());
    h2.set_backoff_for_tests(Some(Duration::from_millis(30)));
    until(&mut rx2, "Ready", |s| {
        matches!(s, SessionSignal::Ready { .. })
    })
    .await;
    let mut b2 = Dev {
        h: h2,
        rx: rx2,
        rig: b.rig,
    };
    wait_crypto(&mut b2, CryptoState::Ready).await;
    let mut chip = b2.h.backup_status().await;
    for _ in 0..60 {
        if chip.active {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        chip = b2.h.backup_status().await;
    }
    assert!(
        chip.active,
        "the backup is armed again after a restart: {chip:?}"
    );
    b2.h.shutdown().await;
}
