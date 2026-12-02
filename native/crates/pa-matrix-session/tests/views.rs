//! The strip, the encryption page and the login form drawn headless (egui_kittest, AccessKit
//! queries): exact strings, which controls exist in which crypto state, and the intents they
//! return (MATRIX-22, MATRIX-23 .. 31, MATRIX-09 .. 11, MATRIX-97).
#![allow(missing_docs)]

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use pa_matrix_session::views::{
    BackupBusy, EncryptionDrafts, EncryptionView, KeyFileChoice, LoginDrafts, LoginView, StripView,
    connection_strip, encryption_dialogs, login_view,
};
use pa_matrix_session::{
    BackupStatus, BootRefusal, ConnStatus, CryptoState, DeviceInfo, Devices, Intent, LoginRequest,
};

type H<S> = egui_kittest::Harness<'static, S>;

struct Strip {
    view: StripView,
    intents: Vec<Intent>,
}

fn strip(view: StripView) -> H<Strip> {
    pa_kit::testing::harness_state(
        egui::vec2(700.0, 200.0),
        Strip {
            view,
            intents: Vec::new(),
        },
        |ui, s: &mut Strip| {
            let v = s.view.clone();
            s.intents.extend(connection_strip(ui, &v));
        },
    )
}

fn strip_view(status: ConnStatus) -> StripView {
    StripView {
        status,
        phase: None,
        own_mxid: "@alice:example.org".into(),
        crypto: CryptoState::Ready,
        notifications_on: true,
        avatar: None,
        warning: None,
        wipe_failed: false,
        compact: false,
    }
}

#[test]
fn matrix_22_97_strip_labels_and_names() {
    for (status, label) in [
        (ConnStatus::Connecting, "Connecting…"),
        (ConnStatus::Syncing, "Syncing…"),
        (ConnStatus::Connected, "Connected"),
        (ConnStatus::Reconnecting, "Reconnecting…"),
        (ConnStatus::Offline, "Offline"),
        (ConnStatus::SignedOut, "Signed out"),
    ] {
        let mut h = strip(strip_view(status));
        h.run();
        h.get_by_label(label);
        h.get_by_role_and_label(Role::Button, "Change your profile picture");
        h.get_by_role_and_label(Role::Button, "Encryption");
        h.get_by_role_and_label(Role::Button, "Notifications");
        h.get_by_role_and_label(Role::Button, "Sign out");
        h.get_by_label("@alice:example.org");
        let retry = h
            .query_by_role_and_label(Role::Button, "Retry now")
            .is_some();
        assert_eq!(
            retry,
            matches!(status, ConnStatus::Reconnecting | ConnStatus::Offline),
            "{status:?}"
        );
    }
}

#[test]
fn matrix_22_the_boot_phase_replaces_the_label() {
    let mut v = strip_view(ConnStatus::Connecting);
    v.phase = Some("Starting encryption…".into());
    let mut h = strip(v);
    h.run();
    h.get_by_label("Starting encryption…");
    assert!(h.query_by_label("Connecting…").is_none());
}

#[test]
fn matrix_22_strip_buttons_return_their_intents() {
    let mut h = strip(strip_view(ConnStatus::Reconnecting));
    h.run();
    h.get_by_role_and_label(Role::Button, "Retry now").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Encryption").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Notifications")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Sign out").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Change your profile picture")
        .click();
    h.run();
    assert_eq!(
        h.state().intents,
        vec![
            Intent::RetryNow,
            Intent::OpenEncryption,
            Intent::OpenNotifications,
            Intent::AskSignOut,
            Intent::ChangePicture
        ]
    );
}

#[test]
fn matrix_20_16_the_banners_sit_under_the_strip() {
    let mut v = strip_view(ConnStatus::Connected);
    v.warning = Some("Encryption keys can't be saved on this device — you'll be asked to unlock again after a restart.".into());
    v.wipe_failed = true;
    let mut h = strip(v);
    h.run();
    h.get_by_label("Encryption keys can't be saved on this device — you'll be asked to unlock again after a restart.");
    h.get_by_label("Some encryption data could not be deleted from this device. Close other windows of this app and restart.");
}

// ------------------------------------------------------------------------------ encryption

struct Enc {
    view: EncryptionView,
    drafts: EncryptionDrafts,
    intents: Vec<Intent>,
}

fn enc(view: EncryptionView) -> H<Enc> {
    pa_kit::testing::harness_state(
        egui::vec2(640.0, 1400.0),
        Enc {
            view,
            drafts: EncryptionDrafts::default(),
            intents: Vec::new(),
        },
        |ui, s: &mut Enc| {
            let v = s.view.clone();
            let out = encryption_dialogs(ui, &v, &mut s.drafts);
            s.intents.extend(out);
        },
    )
}

fn view(crypto: CryptoState) -> EncryptionView {
    EncryptionView {
        crypto,
        pa_user_id: "pa-alice".into(),
        ..EncryptionView::default()
    }
}

fn has(h: &H<Enc>, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

fn button<'a>(h: &'a H<Enc>, label: &'a str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::Button, label)
}

fn field<'a>(h: &'a H<Enc>, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_by_role_and_label(Role::PasswordInput, label)
        .or_else(|| h.query_by_role_and_label(Role::TextInput, label))
        .unwrap_or_else(|| panic!("no field {label:?}"))
}

fn type_into(h: &mut H<Enc>, label: &str, text: &str) {
    field(h, label).focus();
    h.run();
    field(h, label).type_text(text);
    h.run();
}

#[test]
fn matrix_23_the_recovery_group_follows_the_crypto_state() {
    for (state, never, locked, ready, unknown) in [
        (CryptoState::Unknown, false, false, false, true),
        (CryptoState::NeverSetUp, true, false, false, false),
        (CryptoState::Locked, false, true, false, false),
        (CryptoState::WrongKey, false, true, false, false),
        (CryptoState::Unlocking, false, true, false, false),
        (CryptoState::Ready, false, false, true, false),
        (CryptoState::MemoryOnly, false, false, false, false),
    ] {
        let mut h = enc(view(state));
        h.run();
        h.get_by_label("RECOVERY");
        assert_eq!(
            has(
                &h,
                "Your account has no encryption recovery. Without it, signing in on a new device can't read your encrypted history."
            ),
            never,
            "{state:?}"
        );
        assert_eq!(
            h.query_by_role_and_label(Role::PasswordInput, "Recovery key or phrase")
                .is_some(),
            locked,
            "{state:?}"
        );
        assert_eq!(
            has(&h, "Recovery is set up and this device is unlocked."),
            ready,
            "{state:?}"
        );
        assert_eq!(
            has(&h, "Couldn't check your recovery status."),
            unknown,
            "{state:?}"
        );
        assert_eq!(
            has(&h, "KEY BACKUP"),
            ready,
            "{state:?}: the backup group is for `ready` only"
        );
    }
}

#[test]
fn matrix_24_unlock_clears_the_field_then_asks_and_an_empty_one_does_nothing() {
    let mut h = enc(view(CryptoState::Locked));
    h.run();
    button(&h, "Unlock").click();
    h.run();
    assert!(h.state().intents.is_empty(), "empty input does nothing");
    type_into(&mut h, "Recovery key or phrase", "EsTc 1234");
    button(&h, "Unlock").click();
    h.run();
    assert_eq!(h.state().intents, vec![Intent::Unlock("EsTc 1234".into())]);
    assert!(
        h.state().drafts.unlock.is_empty(),
        "cleared before the check"
    );
    h.state_mut().intents.clear();
    // Cancel resolves the request and clears the field.
    type_into(&mut h, "Recovery key or phrase", "abc");
    button(&h, "Cancel").click();
    h.run();
    assert_eq!(h.state().intents, vec![Intent::CancelUnlock]);
    assert!(h.state().drafts.unlock.is_empty());
}

#[test]
fn matrix_24_25_label_and_lines() {
    let mut v = view(CryptoState::WrongKey);
    v.secret_request_has_passphrase = false;
    let mut h = enc(v);
    h.run();
    h.get_by_role_and_label(Role::PasswordInput, "Recovery key");
    assert!(h.query_by_label("Recovery key or phrase").is_none());
    h.get_by_label("That recovery key or phrase didn't work.");
    // A busy unlock: the button reads Checking… and is disabled.
    let mut v = view(CryptoState::Unlocking);
    v.unlock_busy = true;
    let mut h = enc(v);
    h.run();
    assert!(button(&h, "Checking…").accesskit_node().is_disabled());
    // The local error line.
    let mut v = view(CryptoState::Locked);
    v.unlock_err = Some("This account uses a recovery key, not a phrase.".into());
    let mut h = enc(v);
    h.run();
    h.get_by_label("This account uses a recovery key, not a phrase.");
}

#[test]
fn matrix_26_set_up_recovery_and_the_revealed_key() {
    let mut h = enc(view(CryptoState::NeverSetUp));
    h.run();
    button(&h, "Set up recovery").click();
    h.run();
    assert_eq!(h.state().intents, vec![Intent::SetUpRecovery]);
    // While the key is revealed: the set-up panel, the ready line and the backup group are hidden.
    let mut v = view(CryptoState::NeverSetUp);
    v.revealed_key = Some("EsTc 1234 abcd".into());
    let mut h = enc(v);
    h.run();
    h.get_by_label("Save this now. It is the only way back into your encrypted history.");
    assert!(h.query_by_label("Set up recovery").is_none());
    button(&h, "Copy").click();
    h.run();
    button(&h, "I've saved it").click();
    h.run();
    assert_eq!(
        h.state().intents,
        vec![
            Intent::Kit(pa_kit::KitIntent::Copy("EsTc 1234 abcd".into())),
            Intent::KeySaved
        ]
    );
    let mut v = view(CryptoState::Ready);
    v.revealed_key = Some("k".into());
    let mut h = enc(v);
    h.run();
    assert!(!has(&h, "KEY BACKUP") && !has(&h, "Recovery is set up and this device is unlocked."));
    // The setup error shows under the button.
    let mut v = view(CryptoState::NeverSetUp);
    v.setup_err = Some("Cancelled.".into());
    let mut h = enc(v);
    h.run();
    h.get_by_label("Cancelled.");
}

#[test]
fn matrix_27_the_backup_group() {
    let mut v = view(CryptoState::Ready);
    v.backup = Some(BackupStatus {
        version: Some("3".into()),
        active: true,
    });
    let mut h = enc(v);
    h.run();
    h.get_by_label("Backup v3 — active");
    assert!(
        !button(&h, "Restore from backup")
            .accesskit_node()
            .is_disabled()
    );
    button(&h, "Restore from backup").click();
    h.run();
    button(&h, "Connect backup").click();
    h.run();
    assert_eq!(
        h.state().intents,
        vec![Intent::RestoreBackup, Intent::ConnectBackup]
    );

    let mut h = enc(view(CryptoState::Ready));
    h.run();
    h.get_by_label("Not connected");
    assert!(
        button(&h, "Restore from backup")
            .accesskit_node()
            .is_disabled(),
        "restore needs an active backup"
    );

    let mut v = view(CryptoState::Ready);
    v.backup = Some(BackupStatus {
        version: None,
        active: true,
    });
    v.backup_busy = Some(BackupBusy::Restore);
    v.progress_pct = Some(40);
    let mut h = enc(v);
    h.run();
    h.get_by_label("Backup active");
    assert!(button(&h, "Restoring… 40%").accesskit_node().is_disabled());
    assert!(button(&h, "Connect backup").accesskit_node().is_disabled());

    let mut v = view(CryptoState::Ready);
    v.backup_busy = Some(BackupBusy::Connect);
    v.backup_result = Some("Restored 3 of 4 keys.".into());
    let mut h = enc(v);
    h.run();
    button(&h, "Connecting…");
    h.get_by_label("Restored 3 of 4 keys.");
}

#[test]
fn matrix_28_export_validates_in_order_and_clears_on_an_attempt() {
    let mut h = enc(view(CryptoState::Ready));
    h.run();
    button(&h, "Export room keys").click();
    h.run();
    h.get_by_label("Enter a passphrase.");
    assert!(h.state().intents.is_empty());
    type_into(&mut h, "Export passphrase", "short");
    type_into(&mut h, "Confirm export passphrase", "short");
    button(&h, "Export room keys").click();
    h.run();
    h.get_by_label("Passphrase must be at least 8 characters.");
    assert_eq!(
        h.state().drafts.export_pass,
        "short",
        "a validation failure leaves the fields as typed"
    );
    type_into(&mut h, "Export passphrase", "-long-enough");
    button(&h, "Export room keys").click();
    h.run();
    h.get_by_label("Passphrases don't match.");
    type_into(&mut h, "Confirm export passphrase", "-long-enough");
    // Fields now hold "shortlong-enough" twice? The first was appended to; make them equal explicitly.
    let p = h.state().drafts.export_pass.clone();
    h.state_mut().drafts.export_confirm = p.clone();
    h.run();
    button(&h, "Export room keys").click();
    h.run();
    assert_eq!(
        h.state().intents,
        vec![Intent::ExportKeys { passphrase: p }]
    );
    assert!(h.state().drafts.export_pass.is_empty() && h.state().drafts.export_confirm.is_empty());
    h.get_by_label("Anyone with this file and its passphrase can read your encrypted messages.");
}

#[test]
fn matrix_29_import_needs_a_file_and_shows_its_name_and_size() {
    let mut h = enc(view(CryptoState::Ready));
    h.run();
    h.get_by_label("Use the file Element exports with Settings → Encryption → Export room keys.");
    button(&h, "Import keys").click();
    h.run();
    h.get_by_label("Choose a key file first.");
    assert!(h.state().intents.is_empty());
    button(&h, "Choose file…").click();
    h.run();
    assert_eq!(h.state().intents, vec![Intent::ChooseKeyFile]);

    let mut v = view(CryptoState::Ready);
    v.key_file = Some(KeyFileChoice {
        name: "keys.txt".into(),
        size: 2048,
    });
    v.import_result = Some("Imported 3 keys. Older messages should now be readable.".into());
    let mut h = enc(v);
    h.run();
    h.get_by_label("keys.txt (2.0 kB)");
    h.get_by_label("Imported 3 keys. Older messages should now be readable.");
    type_into(&mut h, "Import passphrase", "pass phrase");
    button(&h, "Import keys").click();
    h.run();
    assert_eq!(
        h.state().intents,
        vec![Intent::ImportKeys {
            passphrase: "pass phrase".into()
        }]
    );
    assert!(
        h.state().drafts.import_pass.is_empty(),
        "cleared after the attempt"
    );
    button(&h, "Clear").click();
    h.run();
    assert_eq!(h.state().intents.last(), Some(&Intent::ClearKeyFile));
}

#[test]
fn matrix_29_the_import_passphrase_is_capped_at_256_characters() {
    let mut h = enc(view(CryptoState::Ready));
    h.run();
    type_into(&mut h, "Import passphrase", &"x".repeat(300));
    assert_eq!(h.state().drafts.import_pass.chars().count(), 256);
}

fn device(id: &str, name: Option<&str>, verified: bool, current: bool) -> DeviceInfo {
    DeviceInfo {
        device_id: id.into(),
        display_name: name.map(Into::into),
        ed25519: "abcdefghijkl".into(),
        verified,
        is_current: current,
    }
}

#[test]
fn matrix_30_the_device_panel() {
    let mut v = view(CryptoState::Ready);
    v.devices = None;
    let mut h = enc(v);
    h.run();
    h.get_by_label("OTHER DEVICES (0)");
    h.get_by_label("Loading devices…");
    h.get_by_label("This device belongs to pa-alice.");

    let mut v = view(CryptoState::Ready);
    v.devices = Some(Devices {
        own: device("OWN", None, false, true),
        others: vec![],
    });
    let mut h = enc(v);
    h.run();
    h.get_by_label("This is the only device on your account.");
    h.get_by_label("Not verified");
    h.get_by_role_and_label(Role::TextInput, "Fingerprint");
    h.get_by_label("abcd efgh ijkl");

    let mut v = view(CryptoState::Ready);
    v.devices = Some(Devices {
        own: device("OWN", None, true, true),
        others: vec![
            device("D1", Some("Phone"), true, false),
            device("D2", None, false, false),
        ],
    });
    let mut h = enc(v);
    h.run();
    h.get_by_label("OTHER DEVICES (2)");
    h.get_by_label("Phone");
    h.get_by_label("D1");
    assert_eq!(
        h.query_all_by_label("D2").count(),
        2,
        "no display name: the id is the name and the small line"
    );
    assert!(
        h.query_by_label("This is the only device on your account.")
            .is_none()
    );
    assert_eq!(h.query_all_by_label("Verified ✓").count(), 2, "own and D1");
    assert_eq!(h.query_all_by_label("Not verified").count(), 1, "D2");
    button(&h, "Sign out").click();
    h.run();
    assert_eq!(h.state().intents, vec![Intent::AskSignOut]);
}

#[test]
fn matrix_30_verify_this_device_only_focuses_the_unlock_field() {
    let mut h = enc(view(CryptoState::Locked));
    h.run();
    button(&h, "Verify this device").click();
    h.run();
    h.run();
    assert!(h.state().intents.is_empty());
    assert!(
        field(&h, "Recovery key or phrase")
            .accesskit_node()
            .is_focused()
    );
}

#[test]
fn matrix_31_the_verification_line_is_persistent() {
    let mut v = view(CryptoState::Ready);
    v.verification_note = true;
    let mut h = enc(v);
    h.run();
    h.get_by_label("Another device asked to verify. This client can't do emoji verification yet — unlock with your recovery key instead.");
}

#[test]
fn matrix_20_23_the_unavailable_and_memory_banners() {
    let mut h = enc(view(CryptoState::Unavailable));
    h.run();
    h.get_by_label("Encryption isn't available in this session — restart to try again.");
    assert!(
        button(&h, "Export room keys")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        button(&h, "Verify this device")
            .accesskit_node()
            .is_disabled()
    );
    let mut v = view(CryptoState::MemoryOnly);
    v.memory_storage = true;
    let mut h = enc(v);
    h.run();
    h.get_by_label("Encryption keys can't be saved on this device — you'll be asked to unlock again after a restart.");
}

#[test]
fn matrix_23_retry_of_the_recovery_check() {
    let mut h = enc(view(CryptoState::Unknown));
    h.run();
    button(&h, "Retry").click();
    h.run();
    assert_eq!(h.state().intents, vec![Intent::RetryRecoveryCheck]);
    let mut v = view(CryptoState::Unknown);
    v.recovery_check_busy = true;
    let mut h = enc(v);
    h.run();
    assert!(button(&h, "Retry").accesskit_node().is_disabled());
}

// ---------------------------------------------------------------------------------- login

struct Login {
    view: LoginView,
    drafts: LoginDrafts,
    intents: Vec<Intent>,
}

fn login(view: LoginView) -> H<Login> {
    pa_kit::testing::harness_state(
        egui::vec2(520.0, 700.0),
        Login {
            view,
            drafts: LoginDrafts::default(),
            intents: Vec::new(),
        },
        |ui, s: &mut Login| {
            let v = s.view.clone();
            let out = login_view(ui, &v, &mut s.drafts);
            s.intents.extend(out);
        },
    )
}

fn lfield<'a>(h: &'a H<Login>, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_by_role_and_label(Role::PasswordInput, label)
        .or_else(|| h.query_by_role_and_label(Role::TextInput, label))
        .unwrap_or_else(|| panic!("no field {label:?}"))
}

fn ltype(h: &mut H<Login>, label: &str, text: &str) {
    lfield(h, label).focus();
    h.run();
    lfield(h, label).type_text(text);
    h.run();
}

#[test]
fn matrix_11_login_submits_untrimmed_by_the_button_and_by_enter() {
    let mut h = login(LoginView::default());
    h.run();
    h.get_by_label("HOMESERVER");
    h.get_by_label("ACCOUNT");
    h.get_by_label("Enter your homeserver's address. HTTPS required.");
    ltype(&mut h, "Homeserver", "https://matrix.example.org");
    ltype(&mut h, "User name", " alice ");
    ltype(&mut h, "Password", " pw ");
    h.get_by_role_and_label(Role::Button, "Sign in").click();
    h.run();
    let logins: Vec<_> = h
        .state()
        .intents
        .iter()
        .filter(|i| matches!(i, Intent::Login(_)))
        .cloned()
        .collect();
    assert_eq!(
        logins,
        vec![Intent::Login(LoginRequest {
            homeserver: "https://matrix.example.org".into(),
            user: " alice ".into(),
            password: " pw ".into()
        })]
    );
    // Enter in a field submits too.
    h.state_mut().intents.clear();
    lfield(&h, "Password").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(
        h.state()
            .intents
            .iter()
            .any(|i| matches!(i, Intent::Login(_)))
    );
}

#[test]
fn matrix_11_a_running_login_disables_everything() {
    let mut h = login(LoginView {
        busy: true,
        ..LoginView::default()
    });
    h.run();
    assert!(
        h.get_by_role_and_label(Role::Button, "Signing in…")
            .accesskit_node()
            .is_disabled()
    );
    assert!(lfield(&h, "User name").accesskit_node().is_disabled());
    assert!(lfield(&h, "Password").accesskit_node().is_disabled());
}

#[test]
fn matrix_09_discovery_is_requested_after_the_debounce_and_shows_the_hint() {
    let mut h = login(LoginView::default());
    h.run();
    ltype(&mut h, "Homeserver", "example.org");
    // The harness advances egui's clock by its own step, not by the wall clock.
    h.run_steps(60);
    let d: Vec<_> = h
        .state()
        .intents
        .iter()
        .filter_map(|i| {
            if let Intent::Discover(s) = i {
                Some(s.clone())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(d, vec!["example.org".to_owned()], "asked once");
    h.state_mut().view.hint = Some("Signing in to https://matrix.example.org".into());
    h.run();
    h.get_by_label("Signing in to https://matrix.example.org");
}

#[test]
fn matrix_10_sso_only_replaces_the_form() {
    let mut h = login(LoginView {
        sso_only: true,
        ..LoginView::default()
    });
    h.run();
    h.get_by_label(
        "This homeserver requires single sign-on, which this client does not support yet.",
    );
    assert!(h.query_by_label("HOMESERVER").is_none());
    h.get_by_role_and_label(Role::Button, "Try a different homeserver")
        .click();
    h.run();
    assert_eq!(h.state().intents, vec![Intent::TryDifferentServer]);
}

#[test]
fn matrix_18_19_a_refused_boot_shows_its_message_and_start_fresh() {
    let mut h = login(LoginView {
        refusal: Some(BootRefusal::LockedOut),
        ..LoginView::default()
    });
    h.run();
    h.get_by_label("Matrix is already open in another window of this app. Close the other window and restart this one.");
    assert!(
        h.query_by_role_and_label(Role::Button, "Start fresh")
            .is_none()
    );
    let mut h = login(LoginView {
        refusal: Some(BootRefusal::WipePending),
        ..LoginView::default()
    });
    h.run();
    h.get_by_label(
        "Sign-out did not finish on this device. Restart with other windows of this app closed.",
    );
    h.get_by_label("Start fresh — this device gets new encryption keys. Old messages need your recovery key or an exported key file.");
    h.get_by_role_and_label(Role::Button, "Start fresh").click();
    h.run();
    assert_eq!(h.state().intents, vec![Intent::StartFresh]);
    let mut h = login(LoginView {
        refusal: Some(BootRefusal::Failed("no sqlite".into())),
        ..LoginView::default()
    });
    h.run();
    h.get_by_label("Encryption unavailable — no sqlite");
    let mut h = login(LoginView {
        error: Some("Wrong user name or password.".into()),
        ..LoginView::default()
    });
    h.run();
    h.get_by_label("Wrong user name or password.");
}
