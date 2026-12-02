//! Pictures of the shared dialogs and widgets for `native/scripts/ui-compare.sh`, which sets them
//! beside the original client's.
//!
//!   cargo run -p pa-kit --example ui_shots -- <out-dir> [shot ...]
//!
//! Every dialog is raised through the function the application calls (`dialogs::confirm`, ...,
//! `open_pa_dialog`) and hosted the way pa-app hosts it: pushed on a `ModalStack` that is shown on
//! the context every frame. The text of each is what the original client's real path puts in it
//! (`native/tools/ui-compare/shots/kit.mts`). No window is opened and no server is contacted.

use std::path::Path;

use egui::{Rect, pos2, vec2};
use pa_kit::dialogs::{self, DialogKind, DialogOpts, FormField, outcome};
use pa_kit::testing::{Cut, PICTURE_WINDOW, picture, run_pictures};
use pa_kit::tokens::*;
use pa_kit::{
    ButtonKind, FieldLayout, FieldLook, KitIntent, Modal, ModalStack, PaDialog, PaDialogButton,
    TextField, btn, house_label, open_pa_dialog,
};

/// The viewer has already used the pointer when a dialog opens (the click that raised it), and a
/// browser then shows no focus ring on a button focused by script. A picture has no input, so one
/// press, far from every control, says the same.
fn pointer_used(ctx: &egui::Context, done: &mut bool) {
    if !*done {
        *done = true;
        ctx.input_mut(|i| {
            i.events.push(egui::Event::PointerButton {
                pos: pos2(1.0, 1.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            });
        });
    }
}

/// The size of the reference picture of `name`, which is the box of the dialog.
fn reference_size(out: &Path, name: &str) -> Result<(f32, f32), String> {
    let p = out.join("../electron").join(format!("{name}.png"));
    let (w, h) = image::image_dimensions(&p)
        .map_err(|e| format!("no reference picture {}: {e}", p.display()))?;
    Ok((w as f32, h as f32))
}

/// The dialog `modal`, cut to a rectangle the size of the reference picture, centred in the window
/// as a `<dialog>` is. `whole` keeps the entire window instead (backdrop and all).
fn modal_shot(out: &Path, name: &str, whole: bool, modal: Box<dyn Modal>) -> Result<(), String> {
    let (w, h) = reference_size(out, name)?;
    let (ww, wh) = PICTURE_WINDOW;
    let cut = if whole || std::env::var_os("PA_SHOT_WHOLE").is_some() {
        Cut::Window
    } else {
        Cut::Rect(Rect::from_min_size(
            pos2(((ww - w) / 2.0).floor(), ((wh - h) / 2.0).floor()),
            vec2(w, h),
        ))
    };
    let mut stack = ModalStack::default();
    stack.push(modal);
    let mut used = false;
    picture(out, name, cut, |ctx| {
        pointer_used(ctx, &mut used);
        let mut intents: Vec<KitIntent> = Vec::new();
        stack.show(ctx, &mut intents);
    })
}

fn opts(ok: &str, danger: bool) -> DialogOpts {
    DialogOpts {
        ok_label: Some(ok.into()),
        danger,
        ..DialogOpts::default()
    }
}

fn form(error: Option<&str>) -> Box<dyn Modal> {
    let field = |label: &str, placeholder: &str, password: bool| FormField {
        label: label.into(),
        placeholder: placeholder.into(),
        password,
        ..FormField::default()
    };
    dialogs::build(
        DialogKind::Form {
            fields: vec![
                field("Code", "123456 or a recovery code", false),
                field("Password", "", true),
            ],
        },
        "Turn off two-factor sign-in? Your password alone will sign you in again.",
        "Turn off two-factor sign-in? Your password alone will sign you in again.",
        DialogOpts {
            error: error.map(str::to_owned),
            ..opts("Turn off", true)
        },
        outcome(),
    )
}

const ZONE_DELETE: &str = "Delete zone \"monza\" and its layouts?";

/// `openPaDialog` as `OfficeScene.openZoneAdminsDialog` raises it: a title with the zone's name, a
/// body, and the automatic Cancel in the footer.
fn pa_dialog_shot(out: &Path, name: &str) -> Result<(), String> {
    let (w, h) = reference_size(out, name)?;
    let (ww, wh) = PICTURE_WINDOW;
    let mut stack = ModalStack::default();
    // The body `openZoneAdminsDialog` builds, laid out on its measured rows: a caption (16), the
    // list (17), the grant row (37), the message line (22), and the `.fld` margin below (17).
    let mut who = String::new();
    let body = move |ui: &mut egui::Ui, _: &mut Vec<KitIntent>| {
        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
        house_label(ui, "ZONE ADMINS MAY EDIT THIS ZONE'S LAYOUT", 15.6, DIM);
        ui.add_space(6.0);
        house_label(ui, "No zone-admins yet.", 17.0, TEXT);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let w = ui.available_width() - 61.8 - 8.0;
            let f = TextField {
                placeholder: "login id".into(),
                ..TextField::default()
            };
            f.show_look(
                ui,
                &mut who,
                FieldLayout {
                    id: None,
                    width: Some(w),
                },
                FieldLook::SKIN,
            );
            btn(ui, "Grant", ButtonKind::Primary, false);
        });
        // 46 px to the footer in the original, of which the footer's own 0.4 rem is added by the
        // dialog; the stand-in field is 2 px taller than the original's input.
        ui.add_space(46.0 - 0.4 * REM - 2.0);
    };
    let mut d = PaDialog::new("Zone admins \u{2014} uponu", body);
    d.buttons = Vec::<PaDialogButton>::new();
    open_pa_dialog(&mut stack, d);
    let mut used = false;
    let cut = if std::env::var_os("PA_SHOT_WHOLE").is_some() {
        Cut::Window
    } else {
        Cut::Rect(Rect::from_min_size(
            pos2(((ww - w) / 2.0).floor(), ((wh - h) / 2.0).floor()),
            vec2(w, h),
        ))
    };
    picture(out, name, cut, |ctx| {
        pointer_used(ctx, &mut used);
        let mut intents: Vec<KitIntent> = Vec::new();
        stack.show(ctx, &mut intents);
    })
}

fn main() {
    let mut prompt = |out: &Path, name: &str| {
        modal_shot(
            out,
            name,
            false,
            dialogs::prompt("Rename zone", "Rename zone \"uponu\":", "uponu", outcome()),
        )
    };
    let mut confirm_danger = |out: &Path, name: &str| {
        modal_shot(
            out,
            name,
            false,
            dialogs::confirm("Delete zone", ZONE_DELETE, "Delete", true, outcome()),
        )
    };
    let mut confirm = |out: &Path, name: &str| {
        modal_shot(
            out,
            name,
            false,
            dialogs::confirm(
                "Change server",
                "Disconnect and connect to a different server? You will need to sign in again.",
                "Change server",
                false,
                outcome(),
            ),
        )
    };
    let mut alert = |out: &Path, name: &str| {
        modal_shot(
            out,
            name,
            false,
            dialogs::alert(
                "Password",
                "Password must be at least 6 characters.",
                outcome(),
            ),
        )
    };
    let mut form_plain = |out: &Path, name: &str| modal_shot(out, name, false, form(None));
    let mut form_error = |out: &Path, name: &str| {
        modal_shot(
            out,
            name,
            false,
            form(Some(
                "That code did not match. Check your authenticator app and try again.",
            )),
        )
    };
    let mut window = |out: &Path, name: &str| {
        modal_shot(
            out,
            name,
            true,
            dialogs::confirm("Delete zone", ZONE_DELETE, "Delete", true, outcome()),
        )
    };
    let mut pa = |out: &Path, name: &str| pa_dialog_shot(out, name);
    run_pictures(&mut [
        ("dialog-prompt", &mut prompt),
        ("dialog-confirm-danger", &mut confirm_danger),
        ("dialog-confirm", &mut confirm),
        ("dialog-alert", &mut alert),
        ("dialog-form", &mut form_plain),
        ("dialog-form-error", &mut form_error),
        ("dialog-window", &mut window),
        ("dialog-pa", &mut pa),
    ]);
}
