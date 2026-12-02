//! Offscreen picture of each boot screen for a human to look at (`PA_BOOT_SHOTS=<dir>`); a no-op
//! without the variable, so it needs no GPU on a plain `cargo test`.

use pa_net::auth::SignInResult;
use pa_ui_boot::{BootController, Event, views};

fn shot(name: &str, c: BootController) {
    let Some(dir) = std::env::var_os("PA_BOOT_SHOTS") else {
        return;
    };
    let mut h = pa_kit::testing::builder::<BootController>(egui::vec2(900.0, 700.0))
        .wgpu()
        .build_ui_state(
            |ui, c: &mut BootController| {
                let col = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 700.0));
                let _ = views::show(ui.ctx(), c, col);
            },
            c,
        );
    h.run();
    let img = h.render().expect("render");
    img.save(std::path::Path::new(&dir).join(format!("{name}.png")))
        .unwrap();
}

#[test]
fn probe() {
    let mut c = BootController::new();
    c.step(Event::Start {
        server: None,
        has_token: false,
    });
    shot("connection", c);
    let mut c = BootController::new();
    c.step(Event::Start {
        server: Some("http://127.0.0.1:2567".into()),
        has_token: false,
    });
    c.step(Event::ProviderConfig(Some("Zitadel".into())));
    c.step(Event::Action(pa_ui_boot::Action::Submit));
    shot("signin", c.clone());
    c.drafts.login = "alice".into();
    c.drafts.password = "secret".into();
    c.step(Event::Action(pa_ui_boot::Action::Submit));
    c.step(Event::SignIn(Ok(SignInResult::Refused(
        "Invalid login or password.".into(),
    ))));
    shot("signin-error", c);
    let mut c = BootController::new();
    c.step(Event::Start {
        server: Some("http://h".into()),
        has_token: true,
    });
    c.step(Event::Loading(pa_ui_boot::LoadingEvent::Advance(Some(
        "catalog".into(),
    ))));
    shot("loading", c);
    let mut c = BootController::new();
    c.step(Event::Start {
        server: Some("http://h".into()),
        has_token: true,
    });
    c.step(Event::Loaded);
    c.step(Event::Closed(pa_net::CloseReason::Kicked));
    shot("kicked", c);
}
