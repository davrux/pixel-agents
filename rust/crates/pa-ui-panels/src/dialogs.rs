//! World-message dialogs (ui.md §3.11, §3.15): the portal picker (`portalOptions`), the action
//! iframe (`actionReady {kind: 'iframe'}`), the television dialog (`tvScreenReady`) and furniture
//! speech (`furnitureSay`, the bubble over the piece; the ambient chat line is the chat's).
//!
//! `actionReady` kinds other than `iframe` (`arcade`, `timeClock`, `meetingManager`) belong to
//! the areas that draw them; each reads the same [`ServerMsg`].

use std::collections::HashMap;

use bevy::prelude::*;
use pa_client_core::egui::{self, Align2, Color32, CornerRadius, Frame, Margin, RichText, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::net::{Outbox, ServerMsg, Viewer, ZoneData};
use pa_client_core::server_io::ServerAccess;
use pa_proto::{Pawn, PawnPos};
use serde_json::{Value, json};

use crate::http::{self, Pending, Req};
use crate::state::ViewerSettings;

pub struct DialogsPlugin;

impl Plugin for DialogsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Portal>()
            .init_resource::<ActionIframe>()
            .init_resource::<Tv>()
            .init_resource::<Bubbles>()
            .add_systems(Update, (dialog_messages, portal_follow, tv_net, iframe_mode))
            .add_systems(
                bevy_egui::EguiPrimaryContextPass,
                (draw_portal, draw_iframe, draw_tv, draw_bubbles).in_set(crate::PanelsDraw),
            );
    }
}

// ----------------------------------------------------------------------------------------------

/// The portal picker: one button per zone, closed when the avatar steps off its tile.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct Portal {
    pub zones: Vec<(String, String)>,
    tile: Option<(i32, i32)>,
}

/// An action page (`https://` only), shown beside the world or over it.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct ActionIframe {
    pub url: Option<String>,
    pub overlay: bool,
    /// The browser's DOM element is (re)built when this differs from what is shown.
    shown: Option<(String, bool)>,
}

/// The television dialog.
#[derive(Resource, Default)]
pub struct Tv {
    pub ticket: Option<String>,
    pub showing: bool,
    pub status: Option<(String, bool)>,
    busy: Option<Pending>,
}

/// Furniture speech bubbles, keyed by anchor tile.
#[derive(Resource, Default)]
pub struct Bubbles {
    pub by_tile: HashMap<(i32, i32), (String, f64)>,
}

/// `>120` chars → first 119 + `…`.
pub fn bubble_text(text: &str) -> String {
    if text.chars().count() > 120 {
        text.chars().take(119).chain(std::iter::once('\u{2026}')).collect()
    } else {
        text.to_owned()
    }
}

/// `min(12000, max(5000, 2500 + len * 55))` ms, from the untruncated length.
pub fn bubble_life_secs(text: &str) -> f64 {
    (2500.0 + text.chars().count() as f64 * 55.0).clamp(5000.0, 12000.0) / 1000.0
}

/// The only action pages shown are `https://` ones.
pub fn iframe_url_ok(url: &str) -> bool {
    url.starts_with("https://")
}

fn my_tile(viewer: &Viewer, pawns: &Query<(&Pawn, &PawnPos)>) -> Option<(i32, i32)> {
    let id = viewer.player_id?;
    let (_, p) = pawns.iter().find(|(pw, _)| pw.id == id)?;
    let t = pa_world::TILE as f32;
    Some(((p.0.x / t).floor() as i32, (p.0.y / t).floor() as i32))
}

#[allow(clippy::too_many_arguments)]
fn dialog_messages(
    mut rx: MessageReader<ServerMsg>,
    time: Res<Time<Real>>,
    viewer: Res<Viewer>,
    pawns: Query<(&Pawn, &PawnPos)>,
    settings: Res<ViewerSettings>,
    mut portal: ResMut<Portal>,
    mut iframe: ResMut<ActionIframe>,
    mut tv: ResMut<Tv>,
    mut bubbles: ResMut<Bubbles>,
) {
    let now = time.elapsed_secs_f64();
    for m in rx.read() {
        match m.ty.as_str() {
            "portalOptions" => {
                let zones: Vec<(String, String)> = m
                    .body
                    .get("zones")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|z| {
                                let id = z.get("id")?.as_str()?.to_owned();
                                let label = z.get("label").and_then(Value::as_str).unwrap_or(&id).to_owned();
                                Some((id, label))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if !zones.is_empty() {
                    *portal = Portal {
                        zones,
                        tile: my_tile(&viewer, &pawns),
                    };
                }
            }
            "actionReady" if m.str("kind") == "iframe" => {
                let url = m.str("url");
                if iframe_url_ok(url) {
                    iframe.url = Some(url.to_owned());
                    iframe.overlay = settings.iframe_overlay;
                }
            }
            "tvScreenReady" => {
                let ticket = m.str("ticket");
                if !ticket.is_empty() {
                    *tv = Tv {
                        ticket: Some(ticket.to_owned()),
                        showing: m.bool("showing"),
                        status: None,
                        busy: None,
                    };
                }
            }
            "furnitureSay" => {
                let (Some(col), Some(row)) = (
                    m.body.get("col").and_then(Value::as_f64),
                    m.body.get("row").and_then(Value::as_f64),
                ) else {
                    continue;
                };
                let text = m.str("text");
                if text.is_empty() {
                    continue;
                }
                bubbles.by_tile.insert(
                    (col as i32, row as i32),
                    (bubble_text(text), now + bubble_life_secs(text)),
                );
            }
            _ => {}
        }
    }
}

fn portal_follow(viewer: Res<Viewer>, pawns: Query<(&Pawn, &PawnPos)>, mut portal: ResMut<Portal>) {
    if portal.zones.is_empty() {
        return;
    }
    if let (Some(at), Some(now)) = (portal.tile, my_tile(&viewer, &pawns))
        && at != now
    {
        portal.zones.clear();
    }
}

fn draw_portal(
    mut contexts: bevy_egui::EguiContexts,
    mut portal: ResMut<Portal>,
    mut outbox: ResMut<Outbox>,
) -> Result {
    if portal.zones.is_empty() {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;
    let mut close = false;
    egui::Window::new("portal")
        .id(egui::Id::new("pa-portal"))
        .title_bar(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(kit::panel_frame())
        .show(ctx, |ui| {
            Frame::new().inner_margin(Margin::same(14)).show(ui, |ui| {
                ui.set_min_width(12.0 * tok::REM);
                ui.label(
                    RichText::new("\u{1f6aa} Travel to\u{2026}")
                        .size(16.0)
                        .color(tok::TEXT_BRIGHT),
                );
                ui.add_space(6.0);
                for (id, label) in &portal.zones {
                    if kit::button_wide(ui, label.as_str(), Tone::Primary).clicked() {
                        outbox.send("portalGo", json!({ "zone": id }));
                        close = true;
                    }
                }
                if kit::button_wide(ui, "Cancel", Tone::Plain).clicked() {
                    close = true;
                }
            });
        });
    if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        portal.zones.clear();
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------------
// The action iframe.

/// Toggling "Web pages open as an overlay" re-opens an open page in the new mode.
fn iframe_mode(settings: Res<ViewerSettings>, mut iframe: ResMut<ActionIframe>) {
    if settings.is_changed() && iframe.url.is_some() && iframe.overlay != settings.iframe_overlay {
        iframe.overlay = settings.iframe_overlay;
    }
}

fn draw_iframe(mut contexts: bevy_egui::EguiContexts, mut iframe: ResMut<ActionIframe>) -> Result {
    let ctx = contexts.ctx_mut()?;
    let want = iframe.url.clone().map(|u| (u, iframe.overlay));
    if want != iframe.shown {
        iframe.shown = want.clone();
        #[cfg(target_arch = "wasm32")]
        web_iframe::show(want.as_ref());
        // No embedded web view on the desktop: the system browser is the documented fallback.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((url, _)) = &want {
            ctx.open_url(egui::OpenUrl::new_tab(url));
            iframe.url = None;
            iframe.shown = None;
        }
    }
    #[cfg(target_arch = "wasm32")]
    if iframe.url.is_some() && (web_iframe::take_closed() || ctx.input(|i| i.key_pressed(egui::Key::Escape))) {
        iframe.url = None;
        iframe.shown = None;
        web_iframe::show(None);
    }
    let _ = ctx;
    Ok(())
}

#[cfg(target_arch = "wasm32")]
mod web_iframe {
    //! The page as a real `<iframe>` over the canvas, sandboxed like the TypeScript's.
    use std::cell::Cell;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    thread_local! { static CLOSED: Cell<bool> = const { Cell::new(false) }; }

    pub fn take_closed() -> bool {
        CLOSED.with(|c| c.replace(false))
    }

    pub fn show(want: Option<&(String, bool)>) {
        let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
            return;
        };
        if let Some(old) = doc.get_element_by_id("pa-action-iframe") {
            old.remove();
        }
        let Some((url, overlay)) = want else { return };
        let Ok(wrap) = doc.create_element("div") else { return };
        wrap.set_id("pa-action-iframe");
        let geo = if *overlay {
            "left:10vw;top:10vh;width:80vw;height:80vh;border-radius:0.6rem;"
        } else {
            "right:0;top:0;width:35vw;height:100vh;"
        };
        let _ = wrap.set_attribute(
            "style",
            &format!(
                "position:fixed;{geo}z-index:60;display:flex;flex-direction:column;background:#1c1a19;border:2px solid #0a0908;box-shadow:0 12px 28px rgba(0,0,0,.55);font:0.9rem 'FS Pixel Sans',ui-monospace,monospace;color:#f1efec;"
            ),
        );
        let Ok(head) = doc.create_element("div") else { return };
        let _ = head.set_attribute(
            "style",
            "display:flex;align-items:center;gap:0.5rem;padding:0.35rem 0.6rem;border-bottom:2px solid #0a0908;",
        );
        let Ok(title) = doc.create_element("span") else { return };
        let _ = title.set_attribute(
            "style",
            "flex:1;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:#adb0b2;",
        );
        title.set_text_content(Some(url));
        let Ok(close) = doc.create_element("button") else {
            return;
        };
        close.set_text_content(Some("\u{2715} Close"));
        let _ = close.set_attribute(
            "style",
            "font:inherit;color:#f5f3f0;background:#242220;border:2px solid #0a0908;border-radius:0.35rem;padding:0.15rem 0.5rem;cursor:pointer;",
        );
        let cb = Closure::<dyn FnMut()>::new(|| CLOSED.with(|c| c.set(true)));
        if let Some(el) = close.dyn_ref::<web_sys::HtmlElement>() {
            el.set_onclick(Some(cb.as_ref().unchecked_ref()));
        }
        cb.forget();
        let Ok(frame) = doc.create_element("iframe") else {
            return;
        };
        let _ = frame.set_attribute("src", url);
        let _ = frame.set_attribute("sandbox", "allow-scripts allow-same-origin allow-forms allow-popups");
        let _ = frame.set_attribute("style", "flex:1;border:0;background:#fff;");
        let _ = head.append_child(&title);
        let _ = head.append_child(&close);
        let _ = wrap.append_child(&head);
        let _ = wrap.append_child(&frame);
        if let Some(body) = doc.body() {
            let _ = body.append_child(&wrap);
        }
    }
}

// ----------------------------------------------------------------------------------------------
// The television.

fn tv_net(mut tv: ResMut<Tv>) {
    let Some(r) = http::take(&mut tv.busy) else { return };
    match r {
        Ok(r) if r.ok() => *tv = Tv::default(),
        Ok(r) => {
            let why = r
                .body
                .get("error")
                .and_then(Value::as_str)
                .map_or_else(|| format!("HTTP {}", r.status), str::to_owned);
            tv.status = Some((format!("Refused: {why}"), true));
        }
        Err(_) => tv.status = Some(("The server did not answer.".into(), true)),
    }
}

fn draw_tv(mut contexts: bevy_egui::EguiContexts, mut tv: ResMut<Tv>, access: Option<Res<ServerAccess>>) -> Result {
    let Some(ticket) = tv.ticket.clone() else { return Ok(()) };
    let ctx = contexts.ctx_mut()?.clone();
    let mut open = true;
    let pos = ctx.content_rect().center() - Vec2::new(11.0 * tok::REM, 5.0 * tok::REM);
    let busy = tv.busy.is_some();
    let mut clear = false;
    kit::panel(&ctx, "pa-tv", "Television", &mut open, pos, 22.0 * tok::REM, |ui| {
        ui.add(
            egui::Label::new(
                RichText::new("Put a picture or an animated GIF on this screen. Everyone in this zone will see it.")
                    .color(tok::MUTED),
            )
            .wrap(),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled_ui(!busy, |ui| kit::button(ui, "Choose picture\u{2026}", Tone::Primary))
                .inner
                .clicked()
            {
                tv.status = Some(("Choosing a picture is not available in this build yet.".into(), true));
            }
            if tv.showing
                && ui
                    .add_enabled_ui(!busy, |ui| kit::button(ui, "Switch off", Tone::Danger))
                    .inner
                    .clicked()
            {
                clear = true;
            }
        });
        if let Some((s, bad)) = &tv.status {
            ui.label(RichText::new(s).color(if *bad { tok::PRIMARY_TOP } else { tok::DIM }));
        }
    });
    if clear && let Some(a) = access {
        tv.status = None;
        let req = Req {
            method: "POST",
            path: "/tv/screen/clear".into(),
            json: None,
            headers: Vec::new(),
            bytes: None,
        }
        .header("x-pixel-tv", &json!({ "ticket": ticket }).to_string());
        tv.busy = Some(http::spawn(&a, req));
    }
    if !open && !busy {
        *tv = Tv::default();
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------------
// Furniture speech.

fn draw_bubbles(
    mut contexts: bevy_egui::EguiContexts,
    time: Res<Time<Real>>,
    zone: Res<ZoneData>,
    cam: Query<(&Camera, &GlobalTransform), With<Camera2d>>,
    mut bubbles: ResMut<Bubbles>,
) -> Result {
    if bubbles.by_tile.is_empty() {
        return Ok(());
    }
    let now = time.elapsed_secs_f64();
    bubbles.by_tile.retain(|_, (_, until)| *until > now);
    let (Some(layout), Some(catalog), Ok((camera, cam_t))) =
        (zone.layout.as_ref(), zone.catalog.as_ref(), cam.single())
    else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let t = pa_world::TILE as f32;
    let mut gone = Vec::new();
    for (&(col, row), (text, _)) in &bubbles.by_tile {
        // A bubble for furniture this map does not have is dropped.
        let Some(f) = layout.furniture.iter().find(|f| f.col == col && f.row == row) else {
            gone.push((col, row));
            continue;
        };
        let fw = catalog.entry(&f.id).map_or(1, |e| e.footprint_w) as f32;
        let world = Vec3::new((col as f32 + fw / 2.0) * t, -(row as f32 * t - 2.0), 0.0);
        let Ok(at) = camera.world_to_viewport(cam_t, world) else {
            continue;
        };
        egui::Area::new(egui::Id::new(("pa-fbubble", col, row)))
            .order(egui::Order::Background)
            .interactable(false)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(at.x.round(), at.y.round()))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(Color32::from_rgb(0xf7, 0xf5, 0xf2))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(9, 5))
                    .show(ui, |ui| {
                        ui.set_max_width(14.0 * tok::REM);
                        ui.add(egui::Label::new(RichText::new(text).color(Color32::from_rgb(0x18, 0x16, 0x14))).wrap());
                    });
            });
    }
    for k in gone {
        bubbles.by_tile.remove(&k);
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(500));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bubble_rules() {
        assert_eq!(bubble_text("hi"), "hi");
        let long = "x".repeat(130);
        let t = bubble_text(&long);
        assert_eq!(t.chars().count(), 120);
        assert!(t.ends_with('\u{2026}'));
        assert_eq!(bubble_life_secs("hi"), 5.0);
        assert_eq!(bubble_life_secs(&"x".repeat(100)), 8.0);
        assert_eq!(bubble_life_secs(&long), 9.65);
        assert_eq!(bubble_life_secs(&"x".repeat(1000)), 12.0);
    }

    #[test]
    fn only_https_pages() {
        assert!(iframe_url_ok("https://example.org"));
        assert!(!iframe_url_ok("http://example.org"));
        assert!(!iframe_url_ok("javascript:alert(1)"));
    }
}
