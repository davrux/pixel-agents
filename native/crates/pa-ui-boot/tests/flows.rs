//! The boot controller against ui.md 3.1 - 3.4, 4.1 - 4.3 and http.md 3.3 / 3.9: exact strings,
//! order, enabled states and intents, with no widgets in the way.

use pa_net::auth::SignInResult;
use pa_net::{CloseReason, JoinFailure};
use pa_ui_boot::{
    Action, BootController, Drafts, Event, Field, Intent, PairEnd, Screen, SignInMode,
    TokenStoreError, UpdateEvent, UpdateRequest, strings,
};

fn start(server: Option<&str>, token: bool) -> (BootController, Vec<Intent>) {
    let mut c = BootController::new();
    let out = c.step(Event::Start {
        server: server.map(str::to_owned),
        has_token: token,
    });
    (c, out)
}

fn act(c: &mut BootController, a: Action) -> Vec<Intent> {
    c.step(Event::Action(a))
}

fn signed_in_screen() -> BootController {
    let (c, _) = start(Some("http://127.0.0.1:2567"), false);
    assert_eq!(c.screen, Screen::SignIn);
    c
}

#[test]
fn ui_02_http_03_boot_routing_server_then_token_then_world() {
    // no server: connection screen, nothing else asked
    let (c, out) = start(None, true);
    assert_eq!(c.screen, Screen::Connection);
    assert!(out.is_empty());
    // an empty saved server counts as absent
    let (c, _) = start(Some(""), true);
    assert_eq!(c.screen, Screen::Connection);
    // server, no token: sign-in, provider asked, no probe of the server
    let (c, out) = start(Some("https://a.example"), false);
    assert_eq!(c.screen, Screen::SignIn);
    assert_eq!(
        out,
        vec![
            Intent::SetOrigin(Some("https://a.example".into())),
            Intent::ProbeProvider
        ]
    );
    // server and token: straight to the room, no probe
    let (c, out) = start(Some("https://a.example"), true);
    assert_eq!(c.screen, Screen::Loading);
    assert_eq!(
        out,
        vec![
            Intent::SetOrigin(Some("https://a.example".into())),
            Intent::Join
        ]
    );
    // the saved value is used as it is (no validation)
    let (c, _) = start(Some("not a url"), true);
    assert_eq!(c.origin.as_deref(), Some("not a url"));
}

#[test]
fn ui_03_04_http_04_connect_validates_probes_persists_and_rolls_back() {
    let (mut c, _) = start(None, false);
    c.drafts.server = "ftp://a".into();
    assert!(act(&mut c, Action::Connect).is_empty());
    assert_eq!(c.connection.error, "Enter a valid http(s) server URL");
    assert!(!c.connection.busy);
    assert_eq!(c.focus.unwrap().field, Field::Server);

    // valid: origin set BEFORE the probe, busy
    c.drafts.server = "HTTPS://A.Example:443/x?y#z".into();
    let out = act(&mut c, Action::Connect);
    assert_eq!(
        out,
        vec![
            Intent::SetOrigin(Some("https://a.example".into())),
            Intent::Probe("https://a.example".into())
        ]
    );
    assert!(c.connection.busy);
    assert!(c.connection.error.is_empty());
    // a second submit while busy does nothing
    assert!(act(&mut c, Action::Connect).is_empty());

    // unreachable: the previous origin (none) is restored, the fixed text shown
    let out = c.step(Event::Probe(Err("refused".into())));
    assert_eq!(out, vec![Intent::SetOrigin(None)]);
    assert_eq!(c.connection.error, "Server unreachable — check the URL");
    assert!(!c.connection.busy);
    assert_eq!(c.origin, None);

    // reachable, then the persist fails: same message, origin restored
    act(&mut c, Action::Connect);
    let out = c.step(Event::Probe(Ok(())));
    assert_eq!(out, vec![Intent::PersistServer("https://a.example".into())]);
    let out = c.step(Event::ServerPersisted(Err("disk".into())));
    assert_eq!(out, vec![Intent::SetOrigin(None)]);
    assert_eq!(c.connection.error, strings::UNREACHABLE);

    // success without a token continues to sign-in; with one, to the room
    act(&mut c, Action::Connect);
    c.step(Event::Probe(Ok(())));
    let out = c.step(Event::ServerPersisted(Ok(())));
    assert_eq!(c.screen, Screen::SignIn);
    assert_eq!(out, vec![Intent::ProbeProvider]);

    let (mut c, _) = start(None, true);
    c.drafts.server = "http://127.0.0.1:2567".into();
    act(&mut c, Action::Connect);
    c.step(Event::Probe(Ok(())));
    let out = c.step(Event::ServerPersisted(Ok(())));
    assert_eq!(c.screen, Screen::Loading);
    assert_eq!(out, vec![Intent::Join]);
}

#[test]
fn ui_06_07_sign_in_submit_rules() {
    let mut c = signed_in_screen();
    // empty login id: refused locally, nothing sent
    c.drafts.login = "  \t".into();
    assert!(act(&mut c, Action::Submit).is_empty());
    assert_eq!(c.sign_in.error, "Enter a login id.");
    assert_eq!(c.focus.unwrap().field, Field::Login);
    assert!(!c.sign_in.busy);

    // normalised id, password as typed (not trimmed)
    c.drafts.login = "  Alice  ".into();
    c.drafts.password = " pw ".into();
    let out = act(&mut c, Action::Submit);
    assert_eq!(
        out,
        vec![Intent::SignIn {
            login: "alice".into(),
            password: " pw ".into()
        }]
    );
    assert!(c.sign_in.busy);
    // busy: a second submit and the toggle are ignored
    assert!(act(&mut c, Action::Submit).is_empty());
    assert!(act(&mut c, Action::ToggleMode).is_empty());
    assert!(act(&mut c, Action::ChangeServer).is_empty());
}

#[test]
fn ui_05_register_needs_an_admin_token_and_sends_it_trimmed() {
    let mut c = signed_in_screen();
    act(&mut c, Action::ToggleMode);
    assert_eq!(c.sign_in.mode, SignInMode::Register);
    c.drafts.login = "bob".into();
    c.drafts.password = "secret1".into();
    assert!(act(&mut c, Action::Submit).is_empty());
    assert_eq!(
        c.sign_in.error,
        "An admin token is required to create an account."
    );
    assert_eq!(c.focus.unwrap().field, Field::AdminToken);
    c.drafts.admin_token = "  tok  ".into();
    let out = act(&mut c, Action::Submit);
    assert_eq!(
        out,
        vec![Intent::Register {
            login: "bob".into(),
            password: "secret1".into(),
            admin_token: "tok".into()
        }]
    );
}

#[test]
fn ui_05_mode_switch_carries_login_and_password_clears_token_and_picks_focus() {
    let mut c = signed_in_screen();
    c.drafts.login = "bob".into();
    c.drafts.password = "pw".into();
    let out = act(&mut c, Action::ToggleMode);
    // `setMode` re-queries the provider whenever it leaves (or is not) the code step
    assert_eq!(out, vec![Intent::ProbeProvider]);
    assert_eq!(c.sign_in.mode, SignInMode::Register);
    // login already typed: focus goes to the token
    assert_eq!(c.focus.unwrap().field, Field::AdminToken);
    c.drafts.admin_token = "secret".into();
    let out = act(&mut c, Action::ToggleMode);
    assert_eq!(c.sign_in.mode, SignInMode::SignIn);
    assert_eq!(c.drafts.admin_token, "");
    assert_eq!(
        (c.drafts.login.as_str(), c.drafts.password.as_str()),
        ("bob", "pw")
    );
    assert_eq!(out, vec![Intent::ProbeProvider]);
    assert_eq!(c.focus.unwrap().field, Field::Login);
}

#[test]
fn http_07_08_result_texts() {
    let cases: Vec<(Result<SignInResult, String>, &str)> = vec![
        (
            Ok(SignInResult::Refused("Invalid login or password.".into())),
            "Invalid login or password.",
        ),
        (
            Ok(SignInResult::RateLimited),
            "Too many attempts — wait a minute and try again.",
        ),
        (
            Err("connection refused".into()),
            "Sign-in failed — check your connection and try again.",
        ),
    ];
    for (res, text) in cases {
        let mut c = signed_in_screen();
        c.drafts.login = "a".into();
        act(&mut c, Action::Submit);
        c.step(Event::SignIn(res));
        assert_eq!(c.sign_in.error, text);
        assert!(!c.sign_in.busy);
        assert_eq!(c.focus.unwrap().field, Field::Login);
    }
}

#[test]
fn ui_08_totp_second_step() {
    let mut c = signed_in_screen();
    c.drafts.login = "a".into();
    c.drafts.password = "pw".into();
    act(&mut c, Action::Submit);
    let out = c.step(Event::SignIn(Ok(SignInResult::NeedsTotp {
        ticket: "T1".into(),
    })));
    assert!(out.is_empty());
    assert_eq!(c.sign_in.mode, SignInMode::Totp);
    assert_eq!(c.sign_in.ticket.as_deref(), Some("T1"));
    assert_eq!(c.focus.unwrap().field, Field::Code);
    assert!(!c.sign_in.busy);

    // the code as typed
    c.drafts.code = " 123 456 ".into();
    let out = act(&mut c, Action::Submit);
    assert_eq!(
        out,
        vec![Intent::Totp {
            ticket: "T1".into(),
            code: " 123 456 ".into()
        }]
    );
    // ticket still alive: stay, select the code
    c.step(Event::Totp(Ok(SignInResult::TotpRejected {
        message: "Wrong code.".into(),
        restart: false,
    })));
    assert_eq!(c.sign_in.mode, SignInMode::Totp);
    assert_eq!(c.sign_in.error, "Wrong code.");
    let f = c.focus.unwrap();
    assert_eq!((f.field, f.select), (Field::Code, true));

    // ticket dead: back to the password step, password cleared, error shown
    act(&mut c, Action::Submit);
    let out = c.step(Event::Totp(Ok(SignInResult::TotpRejected {
        message: "Code expired.".into(),
        restart: true,
    })));
    assert_eq!(c.sign_in.mode, SignInMode::SignIn);
    assert_eq!(c.drafts.password, "");
    assert_eq!(c.drafts.code, "");
    assert_eq!(c.sign_in.ticket, None);
    assert_eq!(c.sign_in.error, "Code expired.");
    assert_eq!(out, vec![Intent::ProbeProvider]);
    assert_eq!(c.focus.unwrap().field, Field::Password);
}

#[test]
fn ui_10_token_storage_success_and_failures() {
    let mut c = signed_in_screen();
    c.drafts.login = "a".into();
    act(&mut c, Action::Submit);
    let out = c.step(Event::SignIn(Ok(SignInResult::Token("tok".into()))));
    assert_eq!(out, vec![Intent::StoreToken("tok".into())]);
    assert!(c.sign_in.busy);
    // no keyring: the specific message, the screen stays
    let out = c.step(Event::TokenStored(Err(TokenStoreError::NoKeychain)));
    assert!(out.is_empty());
    assert_eq!(c.sign_in.error, strings::NO_KEYCHAIN);
    assert!(c.sign_in.error.starts_with("No system keyring available"));
    assert_eq!(c.screen, Screen::SignIn);
    assert!(!c.sign_in.busy);
    // other failure: generic
    act(&mut c, Action::Submit);
    c.step(Event::SignIn(Ok(SignInResult::Token("tok".into()))));
    c.step(Event::TokenStored(Err(TokenStoreError::Other)));
    assert_eq!(
        c.sign_in.error,
        "Sign-in failed — check your connection and try again."
    );
    // success: join, secrets gone from the drafts
    c.drafts.password = "pw".into();
    act(&mut c, Action::Submit);
    c.step(Event::SignIn(Ok(SignInResult::Token("tok".into()))));
    let out = c.step(Event::TokenStored(Ok(())));
    assert_eq!(out, vec![Intent::Join]);
    assert_eq!(c.screen, Screen::Loading);
    assert_eq!(c.drafts.password, "");
}

#[test]
fn ui_09_provider_pairing_flow() {
    let mut c = signed_in_screen();
    // no provider configured: the button does nothing
    assert!(act(&mut c, Action::Provider).is_empty());
    c.step(Event::ProviderConfig(Some("Zitadel".into())));
    assert_eq!(c.sign_in.provider.as_deref(), Some("Zitadel"));

    assert_eq!(act(&mut c, Action::Provider), vec![Intent::PairStart]);
    // start failure: the text stays on the screen, nothing busy
    c.step(Event::PairStarted(Err(strings_provider_error())));
    assert_eq!(c.sign_in.error, strings_provider_error());
    assert!(!c.sign_in.busy);

    act(&mut c, Action::Provider);
    let out = c.step(Event::PairStarted(Ok("https://idp/auth".into())));
    assert_eq!(
        out,
        vec![
            Intent::OpenExternal("https://idp/auth".into()),
            Intent::PairRun
        ]
    );
    assert!(c.sign_in.busy && c.sign_in.pairing && c.sign_in.waiting_for_provider);
    // while waiting, the provider button is the Cancel button and cancels
    assert_eq!(act(&mut c, Action::Provider), vec![Intent::PairCancel]);
    // a cancelled pairing ends without a message and the label is re-queried
    let out = c.step(Event::PairEnded(PairEnd::Cancelled));
    assert_eq!(out, vec![Intent::ProbeProvider]);
    assert!(c.sign_in.error.is_empty() && !c.sign_in.busy && !c.sign_in.pairing);

    // timed out
    act(&mut c, Action::Provider);
    c.step(Event::PairStarted(Ok("https://idp/auth".into())));
    c.step(Event::PairEnded(PairEnd::TimedOut));
    assert_eq!(c.sign_in.error, "The sign-in took too long — try again.");
    // failure text
    act(&mut c, Action::Provider);
    c.step(Event::PairStarted(Ok("https://idp/auth".into())));
    c.step(Event::PairEnded(PairEnd::Failed("denied".into())));
    assert_eq!(c.sign_in.error, "denied");
    // a token goes to the store
    act(&mut c, Action::Provider);
    c.step(Event::PairStarted(Ok("https://idp/auth".into())));
    let out = c.step(Event::PairEnded(PairEnd::Token("tok".into())));
    assert!(out.contains(&Intent::StoreToken("tok".into())));
}

fn strings_provider_error() -> String {
    "Could not start the sign-in — check your connection and try again.".to_owned()
}

#[test]
fn ui_11_change_server_detour_returns_to_sign_in() {
    let mut c = signed_in_screen();
    c.drafts.login = "bob".into();
    let out = act(&mut c, Action::ChangeServer);
    assert!(out.is_empty());
    assert_eq!(c.screen, Screen::Connection);
    // prefilled with the current origin, selected
    assert_eq!(c.drafts.server, "http://127.0.0.1:2567");
    let f = c.focus.unwrap();
    assert_eq!((f.field, f.select), (Field::Server, true));
    c.drafts.server = "http://127.0.0.1:2568".into();
    act(&mut c, Action::Connect);
    c.step(Event::Probe(Ok(())));
    let out = c.step(Event::ServerPersisted(Ok(())));
    // back to sign-in (never the world), provider re-queried, typed login kept
    assert_eq!(c.screen, Screen::SignIn);
    assert_eq!(out, vec![Intent::ProbeProvider]);
    assert_eq!(c.origin.as_deref(), Some("http://127.0.0.1:2568"));
    assert_eq!(c.drafts.login, "bob");
    assert_eq!(c.focus.unwrap().field, Field::Login);
}

#[test]
fn ui_11_change_server_from_totp_drops_the_ticket() {
    let mut c = signed_in_screen();
    c.drafts.login = "a".into();
    act(&mut c, Action::Submit);
    c.step(Event::SignIn(Ok(SignInResult::NeedsTotp {
        ticket: "T".into(),
    })));
    act(&mut c, Action::ChangeServer);
    assert_eq!(c.sign_in.ticket, None);
    assert_eq!(c.sign_in.mode, SignInMode::SignIn);
}

#[test]
fn ui_12_http_16_reauth_clears_token_shows_sign_in_then_reloads() {
    let (mut c, _) = start(Some("http://h"), true);
    let out = c.step(Event::JoinFailed {
        failure: JoinFailure::Auth,
        zone: "uponu".into(),
    });
    assert_eq!(c.status, "session expired — signing in…");
    assert_eq!(c.screen, Screen::SignIn);
    assert_eq!(out, vec![Intent::ClearToken, Intent::ProbeProvider]);
    // after the next token is stored the app reloads (it does not just join)
    c.drafts.login = "a".into();
    act(&mut c, Action::Submit);
    c.step(Event::SignIn(Ok(SignInResult::Token("t".into()))));
    let out = c.step(Event::TokenStored(Ok(())));
    assert_eq!(out, vec![Intent::Reload]);
}

#[test]
fn ui_13_http_17_sign_out_order() {
    let (mut c, _) = start(Some("http://h"), true);
    c.step(Event::Joined);
    c.step(Event::Loaded);
    let out = c.step(Event::SignOut);
    assert_eq!(out, vec![Intent::SignOut, Intent::ProbeProvider]);
    assert_eq!(c.screen, Screen::SignIn);
    c.drafts.login = "a".into();
    act(&mut c, Action::Submit);
    c.step(Event::SignIn(Ok(SignInResult::Token("t".into()))));
    assert_eq!(c.step(Event::TokenStored(Ok(()))), vec![Intent::Reload]);
}

#[test]
fn ui_14_http_18_change_server_confirmed() {
    let (mut c, _) = start(Some("http://h"), true);
    let out = c.step(Event::ChangeServerConfirmed);
    assert_eq!(out, vec![Intent::ChangeServer]);
    assert_eq!(c.origin, None);
    // the restart lands on the connection screen
    let out = c.step(Event::Start {
        server: None,
        has_token: false,
    });
    assert!(out.is_empty());
    assert_eq!(c.screen, Screen::Connection);
    assert_eq!(
        strings::CHANGE_SERVER_CONFIRM,
        "Disconnect and connect to a different server? You will need to sign in again."
    );
}

#[test]
fn ui_16_17_scene_66_status_and_join_failures() {
    let (mut c, _) = start(Some("http://h"), true);
    assert_eq!(c.status, "connecting…");
    c.step(Event::Joined);
    assert_eq!(c.status, "connected");
    c.step(Event::Viewer {
        protocol: Some(31),
        version: Some("1.2.3".into()),
    });
    assert_eq!(c.status, "connected · 1.2.3");
    // an empty version leaves the line alone
    c.step(Event::Viewer {
        protocol: Some(31),
        version: Some(String::new()),
    });
    assert_eq!(c.status, "connected · 1.2.3");

    let cases: Vec<(JoinFailure, &str, &str, Vec<Intent>)> = vec![
        (
            JoinFailure::Forbidden,
            "wald",
            "that zone is private — returning to the default zone…",
            vec![Intent::FallbackToDefaultZone, Intent::Reload],
        ),
        (
            JoinFailure::Forbidden,
            "uponu",
            "this zone is private",
            vec![Intent::Alert(
                "This zone is private — ask its owner to add you to the access list or invite you in."
                    .into(),
            )],
        ),
        (
            JoinFailure::ZoneLocked,
            "x",
            "connection failed: zone-locked",
            vec![],
        ),
        (
            JoinFailure::Other("boom".into()),
            "x",
            "connection failed: boom",
            vec![],
        ),
    ];
    for (failure, zone, status, intents) in cases {
        let (mut c, _) = start(Some("http://h"), true);
        let out = c.step(Event::JoinFailed {
            failure,
            zone: zone.into(),
        });
        assert_eq!(c.status, status);
        assert_eq!(out, intents);
    }
    // a failed join takes the overlay down (DEV-BOOT-2)
    let (mut c, _) = start(Some("http://h"), true);
    c.step(Event::JoinFailed {
        failure: JoinFailure::Other("x".into()),
        zone: "uponu".into(),
    });
    assert_eq!(c.screen, Screen::World);
    // the last write stays
    c.step(Event::Status("Arrival point set to (3, 4).".into()));
    assert_eq!(c.status, "Arrival point set to (3, 4).");
}

#[test]
fn ui_18_19_curtains() {
    let (mut c, _) = start(Some("http://h"), true);
    c.step(Event::Joined);
    c.step(Event::Loaded);
    // own close and a normal end: nothing
    c.step(Event::Closed(CloseReason::Deliberate));
    c.step(Event::Closed(CloseReason::Code(1000)));
    assert_eq!(c.screen, Screen::World);
    c.step(Event::Closed(CloseReason::ServerGone));
    assert_eq!(c.screen, Screen::Lost);
    assert_eq!(c.step(Event::ServerBack), vec![Intent::Reload]);
    // kicked: no reconnect, Reload once
    let (mut c, _) = start(Some("http://h"), true);
    c.step(Event::Loaded);
    c.step(Event::Closed(CloseReason::Kicked));
    assert_eq!(c.screen, Screen::Kicked);
    assert!(c.step(Event::ServerBack).is_empty());
    assert_eq!(act(&mut c, Action::Reload), vec![Intent::Reload]);
    assert!(
        act(&mut c, Action::Reload).is_empty(),
        "the button disables itself"
    );
}

#[test]
fn ui_20_21_version_gate_states() {
    // below, equal, above 31
    let cases = [
        (Some(30), Some(("Server old", false))),
        (Some(31), None),
        (Some(32), Some(("Update", true))),
        (None, None),
    ];
    for (proto, want) in cases {
        let (mut c, _) = start(Some("http://h"), true);
        let out = c.step(Event::Viewer {
            protocol: proto,
            version: Some("9.9".into()),
        });
        match want {
            None => {
                assert!(!c.chip.visible(), "{proto:?}");
                assert!(out.is_empty());
            }
            Some((label, asks)) => {
                assert!(c.chip.visible());
                assert_eq!(c.chip.label(), label);
                assert_eq!(out == vec![Intent::Update(UpdateRequest::QuietCheck)], asks);
                assert!(c.chip.reason().unwrap().starts_with("protocol: server "));
                assert!(c.chip.reason().unwrap().ends_with(" · server 9.9"));
            }
        }
    }
    // the first reason wins
    let (mut c, _) = start(Some("http://h"), true);
    c.step(Event::Viewer {
        protocol: Some(32),
        version: None,
    });
    c.step(Event::Viewer {
        protocol: Some(30),
        version: None,
    });
    assert_eq!(c.chip.reason(), Some("protocol: server 32, this build 31"));
    // undecodable
    let (mut c, _) = start(Some("http://h"), true);
    let out = c.step(Event::Undecodable("dir 9".into()));
    assert_eq!(c.chip.reason(), Some("undecodable state: dir 9"));
    assert_eq!(out, vec![Intent::Update(UpdateRequest::QuietCheck)]);
}

#[test]
fn ui_20_update_click_state_machine() {
    let mk = || {
        let (mut c, _) = start(Some("http://h"), true);
        c.step(Event::Viewer {
            protocol: Some(32),
            version: None,
        });
        c
    };
    // ahead: click does nothing
    let (mut a, _) = start(Some("http://h"), true);
    a.step(Event::Viewer {
        protocol: Some(30),
        version: None,
    });
    assert!(act(&mut a, Action::ChipClick).is_empty());
    assert!(a.chip.tooltip().starts_with("The server is running an older protocol than this app (protocol: server 30, this build 31)."));

    // happy path
    let mut c = mk();
    assert_eq!(
        act(&mut c, Action::ChipClick),
        vec![Intent::Update(UpdateRequest::Check)]
    );
    assert_eq!(c.chip.label(), "Checking…");
    assert!(!c.chip.enabled());
    assert!(
        act(&mut c, Action::ChipClick).is_empty(),
        "second click ignored"
    );
    assert_eq!(
        c.step(Event::Update(UpdateEvent::CheckAvailable)),
        vec![Intent::Update(UpdateRequest::Download)]
    );
    assert_eq!(c.chip.label(), "Downloading…");
    c.step(Event::Update(UpdateEvent::Progress(41.6)));
    assert_eq!(c.chip.label(), "42 %");
    assert_eq!(
        c.step(Event::Update(UpdateEvent::Downloaded)),
        vec![Intent::Update(UpdateRequest::Install)]
    );
    assert_eq!(c.chip.label(), "Restarting…");

    // failures and their wording
    let fails: Vec<(UpdateEvent, &str)> = vec![
        (
            UpdateEvent::Unsupported("macOS needs a signed build".into()),
            "Not possible here: macOS needs a signed build — click to try again.",
        ),
        (
            UpdateEvent::CheckError("offline".into()),
            "Update check failed: offline — click to try again.",
        ),
        (
            UpdateEvent::DownloadFailed(None),
            "Download failed: unknown error — click to try again.",
        ),
        (
            UpdateEvent::ApiAbsent,
            "This app version cannot update itself yet — click to try again.",
        ),
        (
            UpdateEvent::Failed("boom".into()),
            "boom — click to try again.",
        ),
    ];
    for (ev, tip) in fails {
        let mut c = mk();
        act(&mut c, Action::ChipClick);
        c.step(Event::Update(ev));
        assert_eq!(c.chip.tooltip(), tip);
        assert_eq!(c.chip.label(), "Update");
        assert!(c.chip.enabled());
    }
    // none: becomes Mismatch
    let mut c = mk();
    act(&mut c, Action::ChipClick);
    c.step(Event::Update(UpdateEvent::CheckNone {
        offered: "1.0.0".into(),
    }));
    assert_eq!(c.chip.label(), "Mismatch");
    assert_eq!(
        c.chip.tooltip(),
        "No newer package published yet (the feed offers 1.0.0) — click to try again."
    );
    // the quiet pre-check decides the label before any click
    let mut c = mk();
    c.step(Event::Update(UpdateEvent::Quiet(Some(false))));
    assert_eq!(c.chip.label(), "Mismatch");
    c.step(Event::Update(UpdateEvent::Quiet(None)));
    assert_eq!(c.chip.label(), "Mismatch", "inconclusive leaves it unset");
}

#[test]
fn ui_22_loading_progress() {
    use pa_ui_boot::{LoadingEvent, LoadingProgress};
    let mut p = LoadingProgress::new(0);
    assert_eq!(p.percent(), 0);
    p.advance(Some("a"));
    assert_eq!((p.percent(), p.note()), (100, "a"));
    let mut p = LoadingProgress::new(5);
    p.advance(Some("furniture atlas"));
    assert_eq!(p.percent(), 20);
    p.expect(1);
    p.advance(None);
    assert_eq!((p.percent(), p.note()), (33, "furniture atlas"));
    p.say("waiting for the world");
    assert_eq!(p.percent(), 33);
    p.finish();
    p.finish();
    assert!(p.is_finished());
    assert_eq!(p.percent(), 100);
    // through the controller
    let (mut c, _) = start(Some("http://h"), true);
    c.step(Event::Loading(LoadingEvent::Say("fetching art".into())));
    assert_eq!(c.loading.note(), "fetching art");
    c.step(Event::Loaded);
    assert_eq!(c.screen, Screen::World);
    assert!(c.loading.is_finished());
}

#[test]
fn drafts_are_plain_data() {
    let d = Drafts::default();
    assert!(d.server.is_empty() && d.login.is_empty() && d.password.is_empty());
}
