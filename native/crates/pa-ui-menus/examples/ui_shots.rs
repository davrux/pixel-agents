//! Pictures of this crate's surfaces (the menu bar and its popovers) for
//! `native/scripts/ui-compare.sh`, which sets them beside the original client's.
//!
//!   cargo run -p pa-ui-menus --example ui_shots -- <out-dir> [shot ...]
//!
//! Every surface is drawn by `TopBar::show`, the function the application calls, over a scene in
//! the state the isolated server leaves it in right after the join. No window is opened and no
//! server is contacted.

use std::collections::HashMap;
use std::path::Path;

use egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use pa_kit::testing::{Cut, picture, run_pictures};
use pa_kit::tokens::REM;
use pa_ui_menus::{MenuState, Popover, TopBar};

/// The six bundled skins the isolated server serves, and the avatar the `shots` account owns.
const SKINS: [&str; 7] = [
    "char_0", "char_1", "char_2", "char_3", "char_4", "char_5", "char_6",
];

/// A scene as the isolated server leaves it right after the join: its three zones, an admin
/// account called `shots` (what `native/scripts/test-server.sh token <port> shots` creates), the
/// bundled skins and the account's own avatar.
fn scene() -> pa_scene::Scene {
    use pa_wire::{ServerMsg, ViewerIdentity};
    let mut s = pa_scene::Scene::new("uponu");
    s.on_message(ServerMsg::ViewerIdentity(ViewerIdentity {
        user_id: "shots".into(),
        username: "shots".into(),
        is_admin: true,
        zone_admin: true,
        agent_token: "Wf16FtUNIK-KnoJK1aAqaBKIKWci7l".into(),
        player_skin: Some("pa:shots".into()),
        ..ViewerIdentity::default()
    }));
    let characters: Vec<serde_json::Value> = SKINS
        .iter()
        .chain(std::iter::once(&"pa:shots"))
        .map(|id| serde_json::json!({ "id": id, "data": { "name": id, "artFrame": [16, 32] } }))
        .collect();
    s.on_message(ServerMsg::CharacterSpritesLoaded(
        serde_json::json!({ "characters": characters }),
    ));
    let zone = |id: &str| -> pa_shared::zones::ZoneConfig {
        serde_json::from_value(serde_json::json!({
            "id": id, "label": id, "ownerId": null, "private": false, "locked": false,
            "pets": [],
        }))
        .expect("a zone")
    };
    // The roster the isolated server serves: three dogs, a cat and two birds.
    let named = |names: &[&str]| -> Vec<serde_json::Value> {
        names
            .iter()
            .map(|n| serde_json::json!({ "name": n, "artFrame": [16, 16] }))
            .collect()
    };
    s.on_message(ServerMsg::PetSpritesLoaded(serde_json::json!({
        "dogs": named(&["Emma", "DackelPomm", "Loui"]),
        "cats": named(&["Daisy"]),
        "birds": named(&["Rudi", "Frieda"]),
    })));
    s.on_message(ServerMsg::ZoneList {
        zones: vec![zone("uponu"), zone("monza"), zone("raceway")],
        current: "uponu".into(),
    });
    s
}

/// The front standing frame (column 1 of the first row) of each bundled sheet, as the texture the
/// host's atlas would give the skin swatches; the account's own avatar wears `char_0`.
fn skin_textures(ctx: &Context) -> (Vec<TextureHandle>, HashMap<String, TextureId>) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../assets/characters");
    let mut handles = Vec::new();
    let mut map = HashMap::new();
    for (i, id) in SKINS.iter().enumerate() {
        let Ok(sheet) = image::open(dir.join(format!("{id}.png"))) else {
            continue;
        };
        let frame = image::imageops::crop_imm(&sheet.to_rgba8(), 16, 0, 16, 32).to_image();
        let img = ColorImage::from_rgba_unmultiplied([16, 32], frame.as_raw());
        let h = ctx.load_texture(format!("skin-{i}"), img, TextureOptions::NEAREST);
        map.insert((*id).to_owned(), h.id());
        if i == 0 {
            map.insert("pa:shots".to_owned(), h.id());
        }
        handles.push(h);
    }
    (handles, map)
}

/// The bar with `open` showing, cut to where that surface hangs.
fn menu_shot(
    out: &Path,
    name: &str,
    open: Popover,
    cut: Cut,
    set_up: impl Fn(&mut MenuState),
) -> Result<(), String> {
    let scene = scene();
    let mut menus = MenuState::default();
    menus.bar.desktop = true;
    menus.bar.mumble_supported = true;
    menus.bar.matrix_ready = true;
    set_up(&mut menus);
    let mut skins: Option<(Vec<TextureHandle>, HashMap<String, TextureId>)> = None;
    // A forced scroll offset keeps the area animating towards it, so it is asked for on one frame
    // and then left to settle.
    let wanted = menus.scroll_y.take();
    let mut frame = 0;
    picture(out, name, cut, |ctx| {
        frame += 1;
        menus.scroll_y = wanted.filter(|_| frame == 2);
        let view = scene.view().clone();
        let (_, thumbs) = skins.get_or_insert_with(|| skin_textures(ctx));
        menus.thumbs = thumbs.clone();
        // Set every frame: a picture has no pointer, and nothing may close the popover.
        menus.open = open;
        let _ = TopBar::show(ctx, &view, &mut menus);
    })
}

/// The bar between docked windows `dock_l` and `dock_r` wide, with the status line the isolated
/// server's client shows, over the whole window.
fn squeezed_bar(out: &Path, name: &str, dock_l: f32, dock_r: f32) -> Result<(), String> {
    let scene = scene();
    let mut menus = MenuState::default();
    menus.bar.desktop = true;
    menus.bar.mumble_supported = true;
    menus.bar.matrix_ready = true;
    menus.bar.dock_l = dock_l;
    menus.bar.dock_r = dock_r;
    picture(out, name, Cut::LikeReferenceAt(0.0, 0.0), |ctx| {
        let mut view = scene.view().clone();
        view.status = "connected \u{b7} latest".to_owned();
        let _ = TopBar::show(ctx, &view, &mut menus);
    })
}

/// A dialog or card in the middle of the window, cut to the size of the reference picture.
fn centred(out: &Path, name: &str) -> Result<Cut, String> {
    let p = out.join("../electron").join(format!("{name}.png"));
    let (w, h) = image::image_dimensions(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(Cut::LikeReferenceAt(
        ((1600.0 - w as f32) / 2.0).floor(),
        ((900.0 - h as f32) / 2.0).floor(),
    ))
}

/// What a dialog opened from the Space popover shows, drawn the way `TopBar::show` hosts it.
fn dialog_shot(
    out: &Path,
    name: &str,
    open: impl Fn(&mut MenuState, &pa_scene::Scene),
) -> Result<(), String> {
    let scene = scene();
    let mut menus = MenuState::default();
    open(&mut menus, &scene);
    let cut = centred(out, name)?;
    picture(out, name, cut, |ctx| {
        let view = scene.view().clone();
        let _ = TopBar::show(ctx, &view, &mut menus);
    })
}

fn main() {
    // The bar hangs at 0.75 rem / 0.6 rem, a left popover under it at 0.75 rem / 3.7 rem, a right
    // one ends 0.75 rem before the window's edge.
    let left = Cut::LikeReferenceAt(0.75 * REM, 3.7 * REM);
    let right = Cut::LikeReferenceRightAt(1600.0 - 0.75 * REM, 3.7 * REM);
    let none = |_: &mut MenuState| {};
    // What the isolated server answers `GET /account/totp` with for a fresh account.
    let totp_off = |m: &mut MenuState| {
        m.settings.totp = Some(pa_ui_menus::TotpState {
            enabled: false,
            pending: false,
            recovery_left: 0,
            has_password: true,
        });
    };
    let scrolled = |y: f32| {
        move |m: &mut MenuState| {
            totp_off(m);
            m.scroll_y = Some(y);
        }
    };
    let totp_on = |m: &mut MenuState| {
        m.settings.totp = Some(pa_ui_menus::TotpState {
            enabled: true,
            pending: false,
            recovery_left: 8,
            has_password: true,
        });
        m.settings.sso = Some(pa_ui_menus::SsoLink {
            enabled: true,
            label: "Zitadel".into(),
            linked: false,
            can_disconnect: true,
            reason: None,
        });
    };
    // What `zoneMembers` answers for a zone the `shots` account owns.
    let owner_members = serde_json::json!({
        "id": "uponu",
        "owner": { "userId": "shots", "name": "shots", "isAdmin": true },
        "admins": [],
        "acl": [],
    });
    run_pictures(&mut [
        ("menus-totp-setup", &mut |out, name| {
            dialog_shot(out, name, |m, _| {
                m.settings.totp = Some(pa_ui_menus::TotpState {
                    enabled: false,
                    pending: false,
                    recovery_left: 0,
                    has_password: true,
                });
                let secret = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
                let _ = m.on_account_reply(
                    "/account/totp/setup",
                    Ok(serde_json::json!({
                        "secret": secret,
                        "qrSvg": "-",
                        "uri": format!("otpauth://totp/Pixel:shots?secret={secret}"),
                    })),
                );
            })
        }),
        ("menus-totp-off", &mut |out, name| {
            dialog_shot(out, name, |m, _| {
                m.settings.totp = Some(pa_ui_menus::TotpState {
                    enabled: true,
                    pending: false,
                    recovery_left: 8,
                    has_password: true,
                });
                // The server refuses the code: its own sentence comes back and the form re-opens.
                let _ = m.on_account_reply(
                    "/account/totp/disable",
                    Err(pa_net::NetError::Status {
                        status: 400,
                        reason:
                            "That code did not match. Check your authenticator app and try again."
                                .into(),
                    }),
                );
            })
        }),
        ("menus-zone-settings", &mut |out, name| {
            dialog_shot(out, name, |m, scene| {
                let view = scene.view().clone();
                m.space
                    .on_zone_members(&owner_members, &view, &mut m.dialogs);
            })
        }),
        ("menus-zone-admins", &mut |out, name| {
            dialog_shot(out, name, |m, scene| {
                let zone = scene.view().zones[0].clone();
                m.space.open_admins(&mut m.dialogs, &zone);
            })
        }),
        ("menus-pets", &mut |out, name| {
            dialog_shot(out, name, |m, scene| {
                let view = scene.view().clone();
                m.space.open_pets(&view, &view.zones[0]);
            })
        }),
        ("bar", &mut |out, name| {
            menu_shot(
                out,
                name,
                Popover::None,
                Cut::LikeReferenceAt(0.75 * REM, 0.6 * REM),
                none,
            )
        }),
        // The bar between two docked windows that leave it too little room: the whole window, as
        // the row runs on past the bar's own right edge.
        ("bar-tight", &mut |out, name| {
            squeezed_bar(out, name, 400.0, 330.0)
        }),
        ("bar-squeezed", &mut |out, name| {
            squeezed_bar(out, name, 520.0, 480.0)
        }),
        ("zones", &mut |out, name| {
            menu_shot(out, name, Popover::Zones, left, none)
        }),
        ("space", &mut |out, name| {
            menu_shot(out, name, Popover::Space, left, none)
        }),
        ("menu", &mut |out, name| {
            menu_shot(out, name, Popover::Menu, right, none)
        }),
        ("menus-menu-collapsed", &mut |out, name| {
            menu_shot(out, name, Popover::Menu, right, |m| m.collapsed = true)
        }),
        ("settings", &mut |out, name| {
            menu_shot(out, name, Popover::Settings, right, totp_off)
        }),
        ("menus-settings-mid", &mut |out, name| {
            menu_shot(out, name, Popover::Settings, right, scrolled(760.0))
        }),
        ("menus-settings-end", &mut |out, name| {
            menu_shot(out, name, Popover::Settings, right, scrolled(924.0))
        }),
        ("menus-settings-account", &mut |out, name| {
            menu_shot(out, name, Popover::Settings, right, totp_on)
        }),
        ("help", &mut |out, name| {
            menu_shot(out, name, Popover::Help, right, none)
        }),
        ("menus-help-end", &mut |out, name| {
            menu_shot(out, name, Popover::Help, right, scrolled(1189.0))
        }),
    ]);
}
