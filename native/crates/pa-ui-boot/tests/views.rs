//! The boot screens drawn headless (egui_kittest, AccessKit queries): exact strings, their order,
//! enabled states and the actions they return (ui.md 3.1, 3.18, 3.19, UI-89).

use egui::accesskit::Role;
use egui::{Rect, pos2};
use egui_kittest::kittest::{NodeT, Queryable};
use pa_net::CloseReason;
use pa_net::auth::SignInResult;
use pa_ui_boot::{Action, BootController, Event, Intent, Screen, UpdateEvent, strings, views};

struct App {
    c: BootController,
    intents: Vec<Intent>,
}

fn column() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(900.0, 700.0))
}

fn app(c: BootController) -> egui_kittest::Harness<'static, App> {
    pa_kit::testing::harness_state(
        egui::vec2(900.0, 700.0),
        App {
            c,
            intents: Vec::new(),
        },
        |ui, s: &mut App| {
            let actions = views::show(ui.ctx(), &mut s.c, column());
            for a in actions {
                let out = s.c.step(Event::Action(a));
                s.intents.extend(out);
            }
        },
    )
}

fn booted(server: Option<&str>, token: bool) -> BootController {
    let mut c = BootController::new();
    c.step(Event::Start {
        server: server.map(str::to_owned),
        has_token: token,
    });
    c
}

fn field<'a>(h: &'a egui_kittest::Harness<'static, App>, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_by_role_and_label(Role::TextInput, label)
        .or_else(|| h.query_by_role_and_label(Role::PasswordInput, label))
        .unwrap_or_else(|| panic!("no field labelled {label:?}"))
}

fn has_field(h: &egui_kittest::Harness<'static, App>, label: &str) -> bool {
    h.query_by_role_and_label(Role::TextInput, label).is_some()
        || h.query_by_role_and_label(Role::PasswordInput, label)
            .is_some()
}

fn button<'a>(
    h: &'a egui_kittest::Harness<'static, App>,
    label: &'a str,
) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::Button, label)
}

fn type_into(h: &mut egui_kittest::Harness<'static, App>, label: &str, text: &str) {
    field(h, label).focus();
    h.run();
    field(h, label).type_text(text);
    h.run();
}

#[test]
fn ui_03_connection_screen_strings_and_connect() {
    let mut h = app(booted(None, false));
    h.run();
    h.get_by_label("Connect to server");
    h.get_by_label("Enter the address of the pixel-agents server you want to join.");
    button(&h, "Connect");
    // the field is focused by the controller's request; type and press the button
    type_into(&mut h, "Server URL", "http://127.0.0.1:2567/x");
    assert_eq!(h.state().c.drafts.server, "http://127.0.0.1:2567/x");
    button(&h, "Connect").click();
    h.run();
    assert_eq!(
        h.state().intents,
        vec![
            Intent::SetOrigin(Some("http://127.0.0.1:2567".into())),
            Intent::Probe("http://127.0.0.1:2567".into())
        ]
    );
    // busy: the button says Checking… and is disabled, so is the field
    assert!(button(&h, "Checking…").accesskit_node().is_disabled());
    assert!(field(&h, "Server URL").accesskit_node().is_disabled());
    // the failure text appears, the controls come back
    h.state_mut().c.step(Event::Probe(Err("x".into())));
    h.run();
    h.get_by_label("Server unreachable — check the URL");
    assert!(!button(&h, "Connect").accesskit_node().is_disabled());
}

#[test]
fn ui_03_invalid_url_error_text() {
    let mut h = app(booted(None, false));
    h.run();
    type_into(&mut h, "Server URL", "a.example");
    button(&h, "Connect").click();
    h.run();
    h.get_by_label("Enter a valid http(s) server URL");
    assert!(h.state().intents.is_empty());
}

#[test]
fn ui_05_89_sign_in_elements_per_mode() {
    let mut h = app(booted(Some("http://127.0.0.1:2567"), false));
    h.run();
    // signin: title, hint, login, password, submit, server line, links
    h.get_by_role_and_label(Role::Label, "Sign in");
    button(&h, "Sign in");
    h.get_by_label("Enter your login id and password.");
    field(&h, "Login id");
    field(&h, "Password");
    assert!(!has_field(&h, "Admin token"));
    assert!(!has_field(&h, "Authentication code"));
    h.get_by_label("Signing in to http://127.0.0.1:2567");
    button(&h, "Create an account");
    button(&h, "Change server");
    button(&h, "Developer tools");
    // no provider yet
    assert!(h.query_by_label_contains("Sign in with").is_none());

    // register
    button(&h, "Create an account").click();
    h.run();
    button(&h, "Create account");
    field(&h, "Admin token");
    h.get_by_label("Creating an account on http://127.0.0.1:2567");
    button(&h, "Back to sign in");
    h.get_by_label(
        "Pick a login id and password, and enter the server's admin token. The account it creates is an admin.",
    );
    // back, then a ticket opens the code step
    button(&h, "Back to sign in").click();
    h.run();
    h.state_mut().c.drafts.login = "a".into();
    h.state_mut().c.step(Event::Action(Action::Submit));
    h.state_mut()
        .c
        .step(Event::SignIn(Ok(SignInResult::NeedsTotp {
            ticket: "T".into(),
        })));
    h.run();
    h.get_by_label("Two-factor sign-in");
    field(&h, "Authentication code");
    button(&h, "Verify");
    assert!(!has_field(&h, "Login id"));
    assert!(!has_field(&h, "Password"));
    h.get_by_label(
        "Enter the 6-digit code from your authenticator app — or one of your recovery codes.",
    );
}

#[test]
fn ui_07_sign_in_submit_through_the_form_and_enter() {
    let mut h = app(booted(Some("http://127.0.0.1:2567"), false));
    h.run();
    button(&h, "Sign in").click(); // title is not a button; clicking is harmless
    type_into(&mut h, "Login id", "  Alice ");
    type_into(&mut h, "Password", "pw");
    // Enter in a field submits
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(
        h.state().intents,
        vec![Intent::SignIn {
            login: "alice".into(),
            password: "pw".into()
        }]
    );
    // busy: every input and the links are disabled, the submit says Signing in…
    assert!(button(&h, "Signing in…").accesskit_node().is_disabled());
    assert!(field(&h, "Login id").accesskit_node().is_disabled());
    assert!(
        button(&h, "Create an account")
            .accesskit_node()
            .is_disabled()
    );
    assert!(button(&h, "Change server").accesskit_node().is_disabled());
    // Developer tools stays usable while a request is in flight
    assert!(!button(&h, "Developer tools").accesskit_node().is_disabled());
    button(&h, "Developer tools").click();
    h.run();
    assert!(h.state().intents.contains(&Intent::ToggleDevTools));
}

#[test]
fn ui_09_provider_button_and_separator() {
    let mut c = booted(Some("http://127.0.0.1:2567"), false);
    c.step(Event::ProviderConfig(Some("Zitadel".into())));
    let mut h = app(c);
    h.run();
    button(&h, "Sign in with Zitadel");
    h.get_by_label("or sign in with a password");
    button(&h, "Sign in with Zitadel").click();
    h.run();
    assert_eq!(h.state().intents, vec![Intent::PairStart]);
    // waiting: the same button is Cancel, still enabled while everything else is not
    h.state_mut()
        .c
        .step(Event::PairStarted(Ok("https://idp".into())));
    h.run();
    assert!(
        !button(&h, "Cancel — waiting for your browser…")
            .accesskit_node()
            .is_disabled()
    );
    assert!(field(&h, "Login id").accesskit_node().is_disabled());
    // the code step hides the provider
    let mut c = booted(Some("http://h"), false);
    c.step(Event::ProviderConfig(Some("Zitadel".into())));
    c.drafts.login = "a".into();
    c.step(Event::Action(Action::Submit));
    c.step(Event::SignIn(Ok(SignInResult::NeedsTotp {
        ticket: "T".into(),
    })));
    let mut h = app(c);
    h.run();
    assert!(h.query_by_label_contains("Sign in with").is_none());
}

#[test]
fn ui_18_19_curtains_drawn() {
    let mut c = booted(Some("http://h"), true);
    c.step(Event::Loaded);
    c.step(Event::Closed(CloseReason::ServerGone));
    let mut h = app(c);
    h.run();
    h.get_by_label("Connection lost — reconnecting…");

    let mut c = booted(Some("http://h"), true);
    c.step(Event::Loaded);
    c.step(Event::Closed(CloseReason::Kicked));
    let mut h = app(c);
    h.run();
    h.get_by_role_and_label(Role::Label, "Kicked");
    h.get_by_label("An admin kicked you out of the world. Reload to rejoin.");
    button(&h, "Reload").click();
    h.run();
    assert_eq!(h.state().intents, vec![Intent::Reload]);
    assert!(button(&h, "Reload").accesskit_node().is_disabled());
}

#[test]
fn ui_22_loading_overlay_drawn() {
    let mut c = booted(Some("http://h"), true);
    assert_eq!(c.screen, Screen::Loading);
    // The engine announces the five steps of a visit when it starts one, as `showLoadingOverlay`
    // is given them; the bar starts out empty and counts nothing of its own.
    c.step(Event::Loading(pa_ui_boot::LoadingEvent::Expect(5)));
    c.step(Event::Loading(pa_ui_boot::LoadingEvent::Advance(Some(
        "furniture atlas".into(),
    ))));
    let mut h = app(c);
    h.run();
    h.get_by_label("Loading the world…");
    h.get_by_label("furniture atlas");
    h.get_by_label("20 %");
    h.state_mut().c.step(Event::Loaded);
    h.run();
    assert!(h.query_by_label("Loading the world…").is_none());
}

#[test]
fn ui_20_chip_view_states() {
    let mk = |proto: u32| {
        let mut c = BootController::new();
        c.step(Event::Viewer {
            protocol: Some(proto),
            version: None,
        });
        c
    };
    let draw = |c: BootController| {
        pa_kit::testing::harness_state(
            egui::vec2(400.0, 120.0),
            App {
                c,
                intents: Vec::new(),
            },
            |ui, s: &mut App| {
                let actions = views::version_chip(ui, &s.c.chip);
                for a in actions {
                    let out = s.c.step(Event::Action(a));
                    s.intents.extend(out);
                }
            },
        )
    };
    let mut h = draw(BootController::new());
    h.run();
    assert!(
        h.query_by_label_contains("⬆").is_none(),
        "hidden until raised"
    );
    let mut h = draw(mk(31));
    h.run();
    assert!(h.query_by_label_contains("⬆").is_none());
    let mut h = draw(mk(30));
    h.run();
    button(&h, "⬆ Server old").click();
    h.run();
    assert!(h.state().intents.is_empty(), "ahead: a click does nothing");
    let mut h = draw(mk(32));
    h.run();
    button(&h, "⬆ Update").click();
    h.run();
    assert_eq!(
        h.state().intents,
        vec![Intent::Update(pa_ui_boot::UpdateRequest::Check)]
    );
    assert!(button(&h, "⬆ Checking…").accesskit_node().is_disabled());
    h.state_mut()
        .c
        .step(Event::Update(UpdateEvent::Progress(7.0)));
    h.run();
    h.get_by_label("⬆ 7 %");
}

#[test]
fn scene_66_status_line_is_ellipsised_at_16_rem_and_keeps_the_full_text() {
    let long = "connection failed: ".to_owned() + &"x".repeat(200);
    let mut h = pa_kit::testing::harness_state(
        egui::vec2(800.0, 100.0),
        long.clone(),
        |ui, s: &mut String| views::status_line(ui, s),
    );
    h.run();
    let node = h.get_by_label(&long);
    assert!(
        node.rect().width() <= 16.0 * 20.0 + 1.0,
        "{}",
        node.rect().width()
    );
    let mut h = pa_kit::testing::harness_state(
        egui::vec2(800.0, 100.0),
        strings::STATUS_INITIAL.to_owned(),
        |ui, s: &mut String| views::status_line(ui, s),
    );
    h.run();
    h.get_by_label("connecting…");
}

#[test]
fn ui_01_install_chrome_is_idempotent() {
    let ctx = egui::Context::default();
    pa_ui_boot::install_chrome(&ctx);
    pa_ui_boot::install_chrome(&ctx);
    assert_eq!(ctx.pixels_per_point(), 1.0);
}
