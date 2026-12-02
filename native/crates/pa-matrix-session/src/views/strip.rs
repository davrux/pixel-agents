//! The connection strip (MATRIX-22, MATRIX-97): dot, label, `Retry now`, own avatar, own MXID, 🔐,
//! 🔔 and ⎋, and the banners under it (the crypto warning, the sticky wipe-failed line).
//!
//! A pure function of [`StripView`]: it draws and returns [`Intent`]s. The accessible names and
//! tooltips are the ones of the table in matrix.md section 3.12.

use egui::{
    Color32, Frame, Margin, Pos2, Rect, Role, Sense, Stroke, TextureId, Ui, WidgetInfo, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{HOVER_FILL, KitIntent, RichText, UserTextOpts, house_label, icon_btn, user_text_ext};

use super::common::{error, link, warn};
use crate::texts;
use crate::types::{ConnStatus, CryptoState, Dot, Intent};

/// The tooltip and name of the own avatar.
pub const AVATAR_TITLE: &str = "Change your profile picture";
/// 🔐: tooltip.
pub const ENCRYPTION_TITLE: &str = "Encryption and keys";
/// 🔐: accessible name.
pub const ENCRYPTION_NAME: &str = "Encryption";
/// 🔔: accessible name.
pub const NOTIFICATIONS_NAME: &str = "Notifications";
/// 🔔: tooltip while notifications are on.
pub const NOTIFICATIONS_TITLE: &str = "Notifications";
/// 🔔: tooltip while they are off.
pub const NOTIFICATIONS_OFF_TITLE: &str = "Desktop notifications — off";
/// ⎋: accessible name.
pub const SIGN_OUT_NAME: &str = "Sign out";

/// What the strip draws.
#[derive(Debug, Clone, PartialEq)]
pub struct StripView {
    /// The sync state.
    pub status: ConnStatus,
    /// The boot phase; shown instead of the status label while it lasts.
    pub phase: Option<String>,
    /// Own MXID (server text).
    pub own_mxid: String,
    /// Drives the 🔐 attention marker.
    pub crypto: CryptoState,
    /// Whether desktop notifications are on (`DevicePrefs::notify`).
    pub notifications_on: bool,
    /// Own avatar, if the model has one loaded; otherwise a tile with the initial.
    pub avatar: Option<TextureId>,
    /// The non-fatal warning under the strip (MATRIX-20, MATRIX-18).
    pub warning: Option<String>,
    /// A wipe left data behind: the banner stays for the rest of the run (MATRIX-16).
    pub wipe_failed: bool,
    /// The window is narrower than 23 rem (MATRIX-98): the own MXID is not drawn and rides the
    /// avatar's tooltip instead.
    pub compact: bool,
}

impl StripView {
    /// The label: the boot phase while there is one, else the status.
    pub fn label(&self) -> &str {
        self.phase.as_deref().unwrap_or_else(|| self.status.label())
    }
}

fn dot(ui: &mut Ui, d: Dot) {
    let color = match d {
        Dot::Live => LIVE,
        Dot::Off => DIM,
        Dot::Warn => WARN,
    };
    let (rect, _) = ui.allocate_exact_size(vec2(12.0, 22.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 5.0, color);
    ui.painter()
        .circle_stroke(rect.center(), 5.0, Stroke::new(1.0, BORDER));
}

fn avatar(ui: &mut Ui, view: &StripView, out: &mut Vec<Intent>) {
    let side = 30.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, AVATAR_TITLE));
    let fill = if resp.hovered() { HOVER_FILL } else { INSET };
    ui.painter().rect_filled(rect, 4.0, fill);
    match view.avatar {
        Some(tex) => {
            ui.painter().image(
                tex,
                rect.shrink(2.0),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        None => {
            let initial: String = view
                .own_mxid
                .trim_start_matches('@')
                .chars()
                .next()
                .map(|c| c.to_uppercase().collect())
                .unwrap_or_default();
            if !initial.is_empty() {
                let mut sink = Vec::new();
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(
                    egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                ));
                user_text_ext(
                    &mut child,
                    &RichText::plain(&initial),
                    &UserTextOpts {
                        size: 18.0,
                        color: TEXT,
                        selectable: false,
                        wrap: false,
                        ..UserTextOpts::default()
                    },
                    &mut sink,
                );
            }
        }
    }
    ui.painter().rect_stroke(
        rect,
        4.0,
        Stroke::new(BORDER_WIDTH, BORDER),
        egui::StrokeKind::Inside,
    );
    if resp.clicked() {
        out.push(Intent::ChangePicture);
    }
    if view.compact && !view.own_mxid.is_empty() {
        resp.on_hover_text(format!("{AVATAR_TITLE}\n{}", view.own_mxid));
    } else {
        resp.on_hover_text(AVATAR_TITLE);
    }
}

/// An icon button whose accessible name differs from its tooltip (the table in 3.12).
fn icon(ui: &mut Ui, glyph: &str, name: &str, tooltip: &str, on: bool) -> egui::Response {
    let r = icon_btn(ui, glyph, "", on);
    r.widget_info(|| {
        let mut i = WidgetInfo::labeled(Role::Button, true, name);
        i.selected = Some(on);
        i
    });
    r.on_hover_text(tooltip)
}

/// MATRIX-22 / MATRIX-97. Draws the strip and, under it, the banners.
pub fn connection_strip(ui: &mut Ui, view: &StripView) -> Vec<Intent> {
    let mut out = Vec::new();
    let mut kit: Vec<KitIntent> = Vec::new();
    Frame::new()
        .fill(RAISED)
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                dot(ui, view.status.dot());
                house_label(ui, view.label(), 18.0, TEXT);
                if view.phase.is_none()
                    && view.status.offers_retry()
                    && link(ui, texts::RETRY_NOW).clicked()
                {
                    out.push(Intent::RetryNow);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
                    if icon(ui, "⎋", SIGN_OUT_NAME, texts::SIGN_OUT_TITLE, false).clicked() {
                        out.push(Intent::AskSignOut);
                    }
                    let (bell, title) = if view.notifications_on {
                        ("🔔", NOTIFICATIONS_TITLE)
                    } else {
                        ("🔔", NOTIFICATIONS_OFF_TITLE)
                    };
                    if icon(ui, bell, NOTIFICATIONS_NAME, title, view.notifications_on).clicked() {
                        out.push(Intent::OpenNotifications);
                    }
                    let attention = view.crypto.needs_attention();
                    let lock = icon(ui, "🔐", ENCRYPTION_NAME, ENCRYPTION_TITLE, false);
                    if attention {
                        // The attention marker: a small amber dot on the corner of the 🔐.
                        let c = Pos2::new(lock.rect.right() - 6.0, lock.rect.top() + 6.0);
                        ui.painter().circle_filled(c, 4.0, WARN);
                        ui.painter().circle_stroke(c, 4.0, Stroke::new(1.0, BORDER));
                    }
                    if lock.clicked() {
                        out.push(Intent::OpenEncryption);
                    }
                    if !view.own_mxid.is_empty() && !view.compact {
                        ui.add_space(4.0);
                        user_text_ext(
                            ui,
                            &RichText::plain(&view.own_mxid),
                            &UserTextOpts {
                                size: 17.0,
                                color: MUTED,
                                wrap: false,
                                selectable: true,
                                ..UserTextOpts::default()
                            },
                            &mut kit,
                        );
                    }
                    avatar(ui, view, &mut out);
                });
            });
        });
    if let Some(w) = &view.warning {
        warn_banner(ui, w);
    }
    if view.wipe_failed {
        wipe_banner(ui);
    }
    out.extend(kit.into_iter().map(Intent::Kit));
    out
}

fn warn_banner(ui: &mut Ui, text: &str) {
    Frame::new()
        .fill(Color32::from_rgb(0x38, 0x2b, 0x1b))
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            warn(ui, text);
        });
}

fn wipe_banner(ui: &mut Ui) {
    Frame::new()
        .fill(DANGER_BOTTOM)
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            error(ui, texts::WIPE_FAILED_BANNER);
        });
}
