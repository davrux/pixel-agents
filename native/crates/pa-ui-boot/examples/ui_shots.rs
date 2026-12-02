//! Pictures of this crate's surfaces (the connection screen and the sign-in overlay in its modes)
//! for `native/scripts/ui-compare.sh`, which sets them beside the original client's.
//!
//!   cargo run -p pa-ui-boot --example ui_shots -- <out-dir> [shot ...]
//!
//! Every surface is drawn by `views::show`, the function the application calls every frame, over
//! a `BootController` that got there the way the application's does (`Event::Start`, then the
//! events the screen reacts to), with the state `native/tools/ui-compare/shots/boot.mts` stages in
//! the original. No window is opened and no server is contacted.

use std::path::Path;

use pa_kit::testing::{Cut, picture, run_pictures};
use pa_net::CloseReason;
use pa_net::auth::SignInResult;
use pa_ui_boot::{Action, BootController, Event, LoadingEvent, Screen, views};

/// The origin the original's isolated server answers on; it is what the sign-in line names.
const ORIGIN: &str = "http://127.0.0.1:2763";

/// The reference box is centred in the 1600x900 window, so the cut is where its height puts it.
fn centred(height: f32) -> Cut {
    Cut::LikeReferenceAt(510.0, ((900.0 - height) / 2.0).round())
}

fn start(server: Option<&str>) -> BootController {
    let mut c = BootController::new();
    c.step(Event::Start {
        server: server.map(str::to_owned),
        has_token: false,
    });
    c
}

/// A screen of the controller, drawn over the whole window and cut to the box.
fn shot(out: &Path, name: &str, height: f32, c: &mut BootController) -> Result<(), String> {
    let column = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0));
    picture(out, name, centred(height), |ctx| {
        let _: Vec<Action> = views::show(ctx, c, column);
    })
}

/// [`shot`] with its own cut.
fn shot_at(out: &Path, name: &str, cut: Cut, c: &mut BootController) -> Result<(), String> {
    let column = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0));
    picture(out, name, cut, |ctx| {
        let _: Vec<Action> = views::show(ctx, c, column);
    })
}

fn signed_out() -> BootController {
    start(Some(ORIGIN))
}

fn filled(mut c: BootController) -> BootController {
    c.drafts.login = "shots".into();
    c.drafts.password = "hunter22".into();
    c
}

/// The credentials sent and the sign-in request in flight.
fn submitted() -> BootController {
    let mut c = filled(signed_out());
    c.step(Event::Action(Action::Submit));
    c
}

/// The server asked for a second factor.
fn totp() -> BootController {
    let mut c = submitted();
    c.step(Event::SignIn(Ok(SignInResult::NeedsTotp {
        ticket: "t-1".into(),
    })));
    c
}

fn with_provider(mut c: BootController) -> BootController {
    c.step(Event::ProviderConfig(Some("Zitadel".into())));
    c
}

/// Sign-in in register mode, a login typed and the form sent without the admin token.
fn register_refused() -> BootController {
    let mut c = signed_out();
    c.step(Event::Action(Action::ToggleMode));
    c.drafts.login = "newuser".into();
    c.step(Event::Action(Action::Submit));
    c
}

fn main() {
    run_pictures(&mut [
        ("boot-connect", &mut |out, name| {
            shot(out, name, 320.0, &mut start(None))
        }),
        ("boot-connect-invalid", &mut |out, name| {
            let mut c = start(None);
            c.step(Event::Action(Action::Connect));
            shot(out, name, 320.0, &mut c)
        }),
        ("boot-connect-unreachable", &mut |out, name| {
            let mut c = start(None);
            c.drafts.server = "http://127.0.0.1:1".into();
            c.step(Event::Action(Action::Connect));
            c.step(Event::Probe(Err("connection refused".into())));
            shot(out, name, 320.0, &mut c)
        }),
        ("boot-connect-busy", &mut |out, name| {
            let mut c = start(None);
            c.drafts.server = "https://pixels.example.com".into();
            c.step(Event::Action(Action::Connect));
            shot(out, name, 320.0, &mut c)
        }),
        ("boot-signin", &mut |out, name| {
            shot(out, name, 486.0, &mut signed_out())
        }),
        ("boot-signin-filled", &mut |out, name| {
            shot(out, name, 486.0, &mut filled(signed_out()))
        }),
        ("boot-signin-error", &mut |out, name| {
            let mut c = submitted();
            c.step(Event::SignIn(Ok(SignInResult::Refused(
                "Wrong login id or password.".into(),
            ))));
            shot(out, name, 486.0, &mut c)
        }),
        ("boot-signin-busy", &mut |out, name| {
            shot(out, name, 486.0, &mut submitted())
        }),
        ("boot-register", &mut |out, name| {
            let mut c = signed_out();
            c.step(Event::Action(Action::ToggleMode));
            shot(out, name, 602.0, &mut c)
        }),
        ("boot-register-error", &mut |out, name| {
            shot(out, name, 602.0, &mut register_refused())
        }),
        ("boot-totp", &mut |out, name| {
            shot(out, name, 396.0, &mut totp())
        }),
        ("boot-totp-error", &mut |out, name| {
            let mut c = totp();
            c.drafts.code = "123456".into();
            c.step(Event::Action(Action::Submit));
            c.step(Event::Totp(Ok(SignInResult::TotpRejected {
                message: "That code did not match.".into(),
                restart: false,
            })));
            shot(out, name, 396.0, &mut c)
        }),
        ("boot-loading", &mut |out, name| {
            // The scene's loading phase, stopped at four of its five steps.
            let mut c = start(Some(ORIGIN));
            c.screen = Screen::Loading;
            c.step(Event::Loading(LoadingEvent::Expect(5)));
            c.step(Event::Loading(LoadingEvent::Advance(Some(
                "furniture atlas".into(),
            ))));
            c.step(Event::Loading(LoadingEvent::Advance(Some(
                "catalog".into(),
            ))));
            c.step(Event::Loading(LoadingEvent::Advance(Some("map".into()))));
            c.step(Event::Loading(LoadingEvent::Advance(Some(
                "characters".into(),
            ))));
            shot_at(out, name, Cut::LikeReferenceAt(593.0, 383.0), &mut c)
        }),
        ("boot-kicked", &mut |out, name| {
            let mut c = start(Some(ORIGIN));
            c.step(Event::Closed(CloseReason::Kicked));
            shot_at(out, name, Cut::LikeReferenceAt(558.0, 360.0), &mut c)
        }),
        ("boot-lost", &mut |out, name| {
            let mut c = start(Some(ORIGIN));
            c.step(Event::Closed(CloseReason::ServerGone));
            shot_at(out, name, Cut::Window, &mut c)
        }),
        ("boot-signin-provider", &mut |out, name| {
            shot(out, name, 576.0, &mut with_provider(signed_out()))
        }),
        ("boot-signin-provider-waiting", &mut |out, name| {
            let mut c = with_provider(signed_out());
            c.step(Event::Action(Action::Provider));
            c.step(Event::PairStarted(Ok("about:blank".into())));
            shot(out, name, 576.0, &mut c)
        }),
    ]);
}
