//! The panel: a left dock (default 26 rem, min 20 rem, compact below 23 rem — MATRIX-98) holding
//! the strip and the view on top of the navigation stack, plus everything that floats over it.

pub mod manage;
pub mod misc;
pub mod popups;
pub mod room;
pub mod rooms;
pub mod session;
pub mod widgets;

use bevy_egui::egui::{self, Key, RichText};
use pa_client_core::kit::{self, tok};
use pa_matrix::text::emoji::Recents;

use crate::media::MediaStore;
use crate::state::{Chat, Fx, Phase, View};

/// Default width.
pub const DEFAULT_W: f32 = 26.0 * tok::REM;
/// Minimum width.
pub const MIN_W: f32 = 20.0 * tok::REM;
/// Below this the layout is compact.
pub const COMPACT_BELOW: f32 = 23.0 * tok::REM;

/// What the frame needs besides the chat.
pub struct Frame<'a> {
    /// Pictures.
    pub media: &'a mut MediaStore,
    /// Emoji recents.
    pub recents: &'a mut Recents,
    /// The app window is focused and visible.
    pub app_visible: bool,
    /// The width the reader last gave the dock (`pa-mx-win-w`): where it opens the first time in
    /// a run. egui keeps a dragged width for the rest of the run itself.
    pub width: Option<f32>,
}

/// What a frame of the panel came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn {
    /// Still open (its ✕ or Escape at the root closes it).
    pub open: bool,
    /// The width it takes from the left edge (the core's `Docks::left`).
    pub dock: f32,
    /// Its own width, which is what [`Frame::width`] takes back (egui's `default_width` sizes the
    /// whole window, so the content width — 4 px less, the stroke — would shrink it every start).
    pub width: f32,
}

/// Draws the panel.
pub fn panel(ctx: &egui::Context, chat: &mut Chat, f: Frame<'_>) -> Drawn {
    let mut open = true;
    let max_w = (ctx.content_rect().width() * 0.7).max(MIN_W);
    let h = ctx.content_rect().height();
    let resp = egui::Window::new("Matrix")
        .id(egui::Id::new("pa-mx-dock"))
        .title_bar(false)
        .collapsible(false)
        .anchor(egui::Align2::LEFT_TOP, egui::Vec2::ZERO)
        .resizable([true, false])
        .default_width(f.width.unwrap_or(DEFAULT_W).clamp(MIN_W, max_w))
        .min_width(MIN_W)
        .max_width(max_w)
        .min_height(h)
        .max_height(h)
        .frame(
            egui::Frame::new()
                .fill(tok::SURFACE)
                .stroke(egui::Stroke::new(tok::BORDER_W, tok::BORDER))
                .inner_margin(egui::Margin::same(0)),
        )
        .show(ctx, |ui| {
            ui.set_min_height(h - 4.0);
            let compact = ui.available_width() < COMPACT_BELOW;
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Matrix").size(16.0).color(tok::TEXT_BRIGHT));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if kit::close_button(ui).clicked() {
                                open = false;
                            }
                        });
                    });
                });
            widgets::separator(ui);
            let m = if compact { 6 } else { 10 };
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(m, 6))
                .show(ui, |ui| {
                    ui.set_min_height(ui.available_height());
                    body(ui, chat, f.media, compact, f.app_visible);
                });
        });
    let Some(resp) = resp else {
        return Drawn {
            open,
            dock: 0.0,
            width: 0.0,
        };
    };
    let rect = resp.response.rect;
    popups::popover(ctx, chat, f.media, f.recents, rect);
    popups::lightbox(ctx, chat, f.media);
    popups::upload_dialog(ctx, chat);
    popups::confirmations(ctx, chat);
    popups::toast(ctx, chat, rect);
    // Escape (MATRIX-06): popovers, dialogs and the composer took theirs already.
    let modal = chat.popover.is_some() || chat.lightbox.is_some() || chat.pending_file.is_some();
    let pointer_in = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| rect.contains(p));
    let focus_in = ctx.memory(|m| m.focused().is_some());
    if !modal && (pointer_in || focus_in) && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        if chat.nav.top().view == View::Rooms || !matches!(chat.phase, Phase::Ready { .. }) {
            chat.fx.push(Fx::ClosePanel);
        } else {
            chat.nav.back();
        }
    }
    Drawn {
        open,
        dock: rect.right().max(0.0),
        width: rect.width(),
    }
}

fn body(ui: &mut egui::Ui, chat: &mut Chat, media: &mut MediaStore, compact: bool, app_visible: bool) {
    match chat.phase.clone() {
        Phase::Starting => {
            ui.add_space(12.0);
            widgets::muted(ui, "Connecting\u{2026}");
        }
        Phase::SignedOut => {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .id_salt("pa-mx-login")
                .show(ui, |ui| {
                    session::login(ui, chat);
                });
        }
        Phase::Ready { .. } => {
            session::strip(ui, chat, media, compact);
            widgets::separator(ui);
            ui.add_space(4.0);
            let top = chat.nav.top().clone();
            let room = top.room.clone().unwrap_or_default();
            match top.view {
                View::Rooms => rooms::rooms(ui, chat, media, compact),
                View::Room => room::room(ui, chat, media, compact, app_visible),
                View::Media => misc::media_view(ui, chat, media, &room),
                View::Threads => misc::threads(ui, chat, &room),
                View::Info => misc::info(ui, chat, media, &room),
                View::Members => manage::members(ui, chat, media, &room),
                View::NewDm => manage::new_dm(ui, chat, media),
                View::NewGroup => manage::new_group(ui, chat),
                View::Join => manage::join(ui, chat),
                View::Encryption => {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .id_salt("pa-mx-enc")
                        .show(ui, |ui| {
                            session::encryption(ui, chat);
                        });
                }
                View::Notifications => session::notifications(ui, chat),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The width the dock reports is the width it opened at, so a stored width comes back as it was
    /// instead of drifting by the frame's stroke every session.
    #[test]
    fn the_reported_width_is_the_width_it_opened_at() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0));
        let (mut chat, mut media, mut recents) = (Chat::default(), MediaStore::default(), Recents::default());
        let mut drawn = None;
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let ctx = ui.ctx();
                drawn = Some(panel(
                    ctx,
                    &mut chat,
                    Frame {
                        media: &mut media,
                        recents: &mut recents,
                        app_visible: true,
                        width: Some(500.0),
                    },
                ));
            });
            // Nothing renders here: the textures are not uploaded anywhere.
            out.textures_delta.clear();
        }
        let d = drawn.expect("drawn");
        assert!(d.open);
        assert_eq!(d.width.round(), 500.0, "{d:?}");
        assert_eq!(d.dock.round(), 500.0, "{d:?}");
    }
}
