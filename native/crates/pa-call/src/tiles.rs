//! One stage tile (CONFERENCE-50..54, 59) and the device rows shared by the window and the popup.

use egui::{Color32, Pos2, Rect, Response, Sense, Ui, UiBuilder, Vec2, vec2};
use pa_conference::{DeviceInfo, DeviceReport, Participant};
use pa_kit::house_label;
use pa_kit::tokens::*;

use crate::Intent;
use crate::skin::{self, RING};
use crate::state::CallState;

/// What the renderer gives for a tile key: the texture and its pixel size.
pub type TexLookup<'a> = &'a dyn Fn(&str) -> Option<(egui::TextureId, Vec2)>;

/// Draws `f` in `rect` (labels laid over a painted tile).
pub(crate) fn put(ui: &mut Ui, rect: Rect, f: impl FnOnce(&mut Ui)) {
    ui.scope_builder(UiBuilder::new().max_rect(rect), f);
}

/// The participant a tile belongs to.
pub(crate) fn participant<'a>(state: &'a CallState, identity: &str) -> Option<&'a Participant> {
    state.participants.iter().find(|p| p.identity == identity)
}

/// The label a tile shows (CONFERENCE-50, 51): `You` for ours, the name else the identity; screens
/// carry `🖥 ` in front.
pub fn tile_label(state: &CallState, tile: &pa_conference::Tile) -> String {
    let who = if tile.local {
        "You".to_owned()
    } else {
        participant(state, &tile.identity)
            .map(|p| p.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| tile.identity.clone())
    };
    if tile.screen {
        format!("🖥 {who}")
    } else {
        who
    }
}

/// Uv rectangle that covers `target` with an image of `img` pixels (cropping), optionally mirrored.
pub fn cover_uv(img: Vec2, target: Vec2, mirror: bool) -> Rect {
    let (sx, sy) = (target.x / img.x, target.y / img.y);
    let s = sx.max(sy);
    let (vw, vh) = (target.x / s / img.x, target.y / s / img.y);
    let (u0, v0) = ((1.0 - vw) / 2.0, (1.0 - vh) / 2.0);
    if mirror {
        Rect::from_min_max(Pos2::new(u0 + vw, v0), Pos2::new(u0, v0 + vh))
    } else {
        Rect::from_min_max(Pos2::new(u0, v0), Pos2::new(u0 + vw, v0 + vh))
    }
}

/// The rectangle a picture of `img` pixels occupies inside `target` when drawn "contain".
pub fn contain_rect(img: Vec2, target: Rect) -> Rect {
    let s = (target.width() / img.x).min(target.height() / img.y);
    Rect::from_center_size(target.center(), img * s)
}

/// How a tile is drawn: the grid's and the filmstrip's, the focused one, theatre's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TileLook {
    /// The name over the picture.
    pub label: bool,
    /// Theatre: no border, no corners, the name in from the edge at 1 rem.
    pub flat: bool,
    /// `object-fit: contain` for a camera (the focused tile; a shared screen always is).
    pub contain: bool,
}

impl TileLook {
    /// A tile of the grid, the filmstrip or the popup.
    pub(crate) const GRID: TileLook = TileLook {
        label: true,
        flat: false,
        contain: false,
    };
}

/// Draws one tile in `rect`; the response senses clicks (focus) and double clicks. A grid tile.
pub(crate) fn draw_tile(
    ui: &mut Ui,
    rect: Rect,
    state: &CallState,
    tile: &pa_conference::Tile,
    tex: TexLookup<'_>,
    show_label: bool,
) -> Response {
    draw_tile_look(
        ui,
        rect,
        state,
        tile,
        tex,
        TileLook {
            label: show_label,
            ..TileLook::GRID
        },
    )
}

/// [`draw_tile`] with a look. The box is `.pa-conf-tile`: a 2 px `#0a0908` border and the control
/// bevel under the picture, radius 0.4 rem; a camera that is off is plain black, a shared screen
/// is framed in red, and a speaker's frame is lit.
pub(crate) fn draw_tile_look(
    ui: &mut Ui,
    rect: Rect,
    state: &CallState,
    tile: &pa_conference::Tile,
    tex: TexLookup<'_>,
    look: TileLook,
) -> Response {
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("pa-call/tile", &tile.key)),
        Sense::click(),
    );
    let label = tile_label(state, tile);
    let part = if tile.screen {
        None
    } else {
        participant(state, &tile.identity)
    };
    // CONFERENCE-52: a muted camera is a black tile with the placeholder.
    let cam_on = tile.screen || part.is_none_or(|p| p.camera);
    let tex_entry = if cam_on { tex(&tile.key) } else { None };
    let radius = if look.flat { 0.0 } else { 0.4 * REM };
    let border = if look.flat { 0.0 } else { BORDER_WIDTH };
    let speaking = part.is_some_and(|p| p.speaking);
    let painter = ui.painter_at(rect.expand(2.0));
    if look.flat {
        painter.rect_filled(rect, 0.0, Color32::BLACK);
    } else if tile.screen {
        // `.screen`: black, a red border and a 1 px lit ring outside it.
        painter.rect_stroke(
            rect.expand(1.0),
            radius + 1.0,
            egui::Stroke::new(1.0, RING),
            egui::StrokeKind::Inside,
        );
        skin::bevel(
            &painter,
            rect,
            radius,
            Color32::BLACK,
            PRIMARY,
            Color32::TRANSPARENT,
            Color32::TRANSPARENT,
        );
    } else if tex_entry.is_some() || (!cam_on && tile.local) {
        // The video's own black, or `.camoff` (which drops the bevel): a camera of ours that was
        // switched off. A remote one that shows nothing keeps the tile's own surface.
        painter.rect(
            rect,
            radius,
            Color32::BLACK,
            egui::Stroke::new(border, if speaking { PRIMARY } else { BORDER }),
            egui::StrokeKind::Inside,
        );
    } else {
        skin::control(&painter, rect, radius, INSET);
    }
    if speaking && !look.flat && !tile.screen {
        painter.rect_stroke(
            rect,
            radius,
            egui::Stroke::new(BORDER_WIDTH, PRIMARY),
            egui::StrokeKind::Inside,
        );
        painter.rect_stroke(
            rect.shrink(BORDER_WIDTH),
            (radius - BORDER_WIDTH).max(0.0),
            egui::Stroke::new(BORDER_WIDTH, RING),
            egui::StrokeKind::Inside,
        );
    }
    let media = rect.shrink(border);
    match tex_entry {
        Some((id, size)) if size.x > 0.0 && size.y > 0.0 => {
            if tile.screen || look.contain {
                // "contain", never cropped; the local camera is still mirrored.
                let r = contain_rect(size, media);
                let (l, rt) = if tile.local && !tile.screen {
                    (1.0, 0.0)
                } else {
                    (0.0, 1.0)
                };
                painter.image(
                    id,
                    r,
                    Rect::from_min_max(Pos2::new(l, 0.0), Pos2::new(rt, 1.0)),
                    Color32::WHITE,
                );
            } else {
                // The local camera is mirrored, a local screen is not (CONFERENCE-51).
                let uv = cover_uv(size, media.size(), tile.local);
                painter.image(id, media, uv, Color32::WHITE);
            }
        }
        _ if !tile.screen => {
            // `.pa-conf-ph`: a 68 px disc with the control bevel and the initials at 1.2 rem.
            let initials = pa_conference::volume::initials(&label);
            let disc = Rect::from_center_size(media.center(), vec2(3.4 * REM, 3.4 * REM));
            // The bevel's flat strips would show as lines on a circle: fill and border only.
            painter.rect(
                disc,
                1.7 * REM,
                DEEP_INSET,
                egui::Stroke::new(BORDER_WIDTH, BORDER),
                egui::StrokeKind::Inside,
            );
            skin::text_centered(ui, disc, &initials, 1.2 * REM, skin::SOFT);
        }
        _ => {}
    }
    if look.label {
        // `.pa-conf-name`: 0.8 rem, white with a dark halo, 0.35 rem in and 0.3 rem up.
        let (size, line, dx, dy) = if look.flat {
            (REM, REM * 1.4, 0.8 * REM, 0.7 * REM)
        } else {
            (
                0.8 * REM,
                1.1 * REM,
                0.35 * REM + border,
                0.3 * REM + border,
            )
        };
        let pos = Pos2::new(rect.left() + dx, rect.bottom() - dy - line);
        skin::text_shadowed(ui, pos, &label, size, line, Color32::WHITE);
    }
    // CONFERENCE-54/59: the mic-off badge belongs to participant tiles, never to screens; it sits
    // in the top right corner, `top:0.35rem; right:0.35rem`.
    if !tile.screen && part.is_some_and(|p| p.mic_muted) {
        let size = 1.1 * REM;
        let pos = Pos2::new(
            rect.right() - 0.35 * REM - border - size * 1.1,
            rect.top() + 0.35 * REM + border,
        );
        skin::text(ui, pos, "🚫", size, size, TEXT, false);
    }
    if let Some(b) = state
        .fx
        .badges
        .iter()
        .find(|b| b.identity == tile.identity && !tile.screen)
    {
        // A reaction's badge takes the top left corner, the mic badge's mirror.
        skin::text(
            ui,
            rect.min + vec2(0.35 * REM + border, 0.35 * REM + border),
            b.emoji,
            24.0,
            28.0,
            TEXT,
            false,
        );
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Tile {label}"))
    });
    resp
}

/// The device pickers (CONFERENCE-81, 85): rows only for kinds with 2+ devices. `labels` are the
/// row captions (`📷 Camera` ... in the window, the bare icons in the popup); with `bare` an
/// unlabelled device shows the icon alone.
pub(crate) fn device_rows(
    ui: &mut Ui,
    d: &DeviceReport,
    labels: [&str; 3],
    bare: bool,
    out: &mut Vec<Intent>,
) -> bool {
    let kinds: [(&str, &str, &[DeviceInfo], &Option<String>, usize); 3] = [
        ("📷", labels[0], &d.cameras, &d.cam_id, 0),
        ("🎙", labels[1], &d.mics, &d.mic_id, 1),
        ("🔊", labels[2], &d.speakers, &d.speaker_id, 2),
    ];
    let mut any = false;
    for (icon, caption, list, active, which) in kinds {
        if list.len() < 2 {
            continue;
        }
        any = true;
        ui.horizontal(|ui| {
            house_label(ui, caption, 17.0, MUTED);
            let name = |i: usize, dv: &DeviceInfo| -> String {
                if !dv.label.is_empty() {
                    dv.label.clone()
                } else if bare {
                    icon.to_owned()
                } else {
                    format!("{icon} {}", i + 1)
                }
            };
            let sel = list
                .iter()
                .position(|dv| Some(&dv.id) == active.as_ref())
                .unwrap_or(0);
            let mut pick = sel;
            let combo = egui::ComboBox::from_id_salt(("pa-call/dev", which))
                .selected_text(name(sel, &list[sel]))
                .width(ui.available_width() - 8.0)
                .show_ui(ui, |ui| {
                    for (i, dv) in list.iter().enumerate() {
                        ui.selectable_value(&mut pick, i, name(i, dv));
                    }
                });
            combo.response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::ComboBox, true, caption.to_owned())
            });
            if pick != sel {
                let id = list[pick].id.clone();
                out.push(match which {
                    0 => Intent::SwitchCamera(id),
                    1 => Intent::SwitchMic(id),
                    _ => Intent::SwitchSpeaker(id),
                });
            }
        });
    }
    any
}
