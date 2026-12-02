//! egui_kittest wgpu snapshots of every widget, rendered offscreen and compared with the committed
//! PNGs in `tests/snapshots/`. Regenerate on purpose with `UPDATE_SNAPSHOTS=1 cargo test -p pa-kit
//! --test snapshots_widgets` and read the images before committing them.

use std::sync::Arc;

use egui::{Color32, ColorImage, TextureOptions, Vec2, vec2};
use egui_kittest::{Harness, HarnessBuilder, SnapshotOptions};
use pa_kit::dialogs;
use pa_kit::testing::{setup, snapshot_harness, text_system_with};
use pa_kit::{
    ButtonKind, KitIntent, MenuRowKind, ModalStack, RichText, TextField, TextHost, UserTextOpts,
    btn, chip, chip_on, icon_btn, list_row, menurow_kind, panel, seg, thumb, user_text,
    user_text_ext,
};
use pa_text::SpanStyle;

const HEBREW: &[u8] = include_bytes!("fonts/NotoSansHebrew-Regular.ttf");
const ARABIC: &[u8] = include_bytes!("fonts/NotoSansArabic-Regular.ttf");

fn opts() -> SnapshotOptions {
    // A GPU's anti-aliasing may differ by a pixel or two from the machine that wrote the PNG.
    SnapshotOptions::new().max_failed_pixels(24)
}

fn snap(name: &str, size: impl Into<Vec2>, ui: impl FnMut(&mut egui::Ui)) {
    let mut h = snapshot_harness(size, ui);
    h.run();
    h.snapshot_options(name, &opts());
}

#[test]
fn buttons() {
    snap("buttons", (520.0, 200.0), |ui| {
        ui.horizontal(|ui| {
            btn(ui, "Cancel", ButtonKind::Normal, false);
            btn(ui, "Save", ButtonKind::Primary, false);
            btn(ui, "Delete", ButtonKind::Danger, false);
        });
        ui.add_space(8.0);
        btn(ui, "Create a space", ButtonKind::Primary, true);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            icon_btn(ui, "🎲", "Roll", false);
            icon_btn(ui, "👁", "Show", true);
        });
    });
}

#[test]
fn panel_with_head_and_body() {
    snap("panel", (460.0, 320.0), |ui| {
        panel(ui, "Settings", true, |ui| {
            if let Some(i) = seg(ui, &["Sound", "Look", "Keys"], 1) {
                let _ = i;
            }
            ui.horizontal(|ui| {
                chip(ui, "Players");
                chip_on(ui, "Names", true);
            });
            btn(ui, "Log out", ButtonKind::Danger, true);
        });
    });
}

#[test]
fn menu_rows_and_list_rows() {
    snap("rows", (460.0, 330.0), |ui| {
        menurow_kind(ui, "Space", Some("3 zones"), MenuRowKind::Normal);
        menurow_kind(ui, "uponu", Some("you are here"), MenuRowKind::Here);
        menurow_kind(ui, "Delete this zone", None, MenuRowKind::Danger);
        list_row(ui, true, |ui| {
            ui.label("selected row");
        });
        list_row(ui, false, |ui| {
            ui.label("plain row");
        });
    });
}

#[test]
fn text_fields() {
    let mut a = String::new();
    let mut b = String::from("hello");
    let mut c = String::from("secret");
    snap("fields", (420.0, 220.0), move |ui| {
        TextField {
            placeholder: "leave empty for no password".into(),
            ..TextField::default()
        }
        .show(ui, &mut a);
        ui.add_space(8.0);
        TextField {
            label: "Name".into(),
            ..TextField::default()
        }
        .show(ui, &mut b);
        ui.add_space(8.0);
        TextField {
            password: true,
            label: "Password".into(),
            ..TextField::default()
        }
        .show(ui, &mut c);
    });
}

#[test]
fn thumbs() {
    let h = snapshot_harness((260.0, 110.0), |_ui| {});
    let tex = {
        let img = ColorImage::new([16, 16], {
            (0..256)
                .map(|i| {
                    if (i / 16 + i % 16) % 2 == 0 {
                        Color32::from_rgb(0xc5, 0x1a, 0x1b)
                    } else {
                        Color32::from_rgb(0xe7, 0xda, 0x00)
                    }
                })
                .collect()
        });
        h.ctx.load_texture("swatch", img, TextureOptions::NEAREST)
    };
    let id = tex.id();
    let mut h2 = HarnessBuilder::<()>::default()
        .with_size((260.0, 110.0))
        .with_pixels_per_point(1.0)
        .with_context_setup(setup)
        .wgpu()
        .build_ui(move |ui| {
            ui.horizontal(|ui| {
                thumb(ui, id, vec2(48.0, 48.0), false);
                thumb(ui, id, vec2(48.0, 48.0), true);
            });
        });
    // The texture belongs to the first harness' context; load it again in this one.
    drop(h);
    let ctx = h2.ctx.clone();
    let img = ColorImage::new([16, 16], vec![Color32::from_rgb(0xc5, 0x1a, 0x1b); 256]);
    let _keep = ctx.load_texture("swatch2", img, TextureOptions::NEAREST);
    h2.run();
    h2.snapshot_options("thumbs", &opts());
}

#[test]
fn rtl_and_colour_emoji_through_user_text() {
    // Gate S4: right-to-left text and colour emoji painted as an egui mesh.
    let mut h: Harness<'_, Vec<KitIntent>> = HarnessBuilder::default()
        .with_size((460.0, 210.0))
        .with_pixels_per_point(1.0)
        .with_context_setup(|ctx| {
            setup(ctx);
            TextHost::install(
                ctx,
                text_system_with([
                    Arc::<[u8]>::from(HEBREW.to_vec().into_boxed_slice()),
                    Arc::<[u8]>::from(ARABIC.to_vec().into_boxed_slice()),
                ]),
            );
        })
        .wgpu()
        .build_ui_state(
            |ui, out: &mut Vec<KitIntent>| {
                user_text(ui, &RichText::plain("שלום עולם hello 🎲 👁"), out);
                user_text(ui, &RichText::plain("مرحبا بالعالم 123"), out);
                let mut r = RichText::plain("a link: ");
                r.push(
                    "example.org",
                    SpanStyle {
                        link: Some("https://example.org".into()),
                        ..SpanStyle::default()
                    },
                );
                r.push(" and ", SpanStyle::default());
                r.push(
                    "code",
                    SpanStyle {
                        code: true,
                        ..SpanStyle::default()
                    },
                );
                user_text_ext(
                    ui,
                    &r,
                    &UserTextOpts {
                        size: 21.0,
                        ..UserTextOpts::default()
                    },
                    out,
                );
            },
            Vec::new(),
        );
    h.run();
    h.snapshot_options("user_text_rtl_emoji", &opts());
}

fn dialog_snap(name: &str, size: impl Into<Vec2>, modal: Box<dyn pa_kit::Modal>) {
    let mut stack = ModalStack::default();
    stack.push(modal);
    let mut h = pa_kit::testing::builder::<(ModalStack, Vec<KitIntent>)>(size)
        .wgpu()
        .build_ui_state(
            |ui, (stack, out): &mut (ModalStack, Vec<KitIntent>)| {
                stack.show(ui.ctx(), out);
            },
            (stack, Vec::new()),
        );
    h.run();
    h.snapshot_options(name, &opts());
}

#[test]
fn dialog_confirm_danger() {
    dialog_snap(
        "dialog_confirm_danger",
        (520.0, 260.0),
        dialogs::confirm(
            "Delete room",
            "Delete the meeting room\nand its link?",
            "Delete",
            true,
            dialogs::outcome(),
        ),
    );
}

#[test]
fn dialog_password_prompt() {
    dialog_snap(
        "dialog_password",
        (560.0, 300.0),
        dialogs::password_prompt("Choose a password", true, None, dialogs::outcome()),
    );
}

#[test]
fn dialog_form_with_error() {
    dialog_snap(
        "dialog_form_error",
        (560.0, 360.0),
        dialogs::build(
            dialogs::DialogKind::Form {
                fields: vec![
                    dialogs::FormField {
                        label: "Code".into(),
                        placeholder: "123456".into(),
                        ..Default::default()
                    },
                    dialogs::FormField {
                        label: "Password".into(),
                        password: true,
                        ..Default::default()
                    },
                ],
            },
            "Two-factor",
            "Enter the code from your app",
            dialogs::DialogOpts {
                error: Some("That code was not right.".into()),
                ok_label: Some("Verify".into()),
                ..Default::default()
            },
            dialogs::outcome(),
        ),
    );
}
