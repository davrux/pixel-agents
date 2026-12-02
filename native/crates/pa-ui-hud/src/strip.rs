//! The bottom-left HUD strip (UI-63): two 2.2 rem square toggles, chat first and the online list
//! second, with the chat button's unread dot (UI-61).

use egui::{Align2, Area, Context, CursorIcon, Id, Order, Pos2, Sense, Ui, vec2};
use pa_kit::tokens::*;

use crate::look::{self, bevel_box};

/// Height reserved for the strip; panels anchored bottom-left start above it (`--pa-hud-bottom`).
pub const HUD_BOTTOM: f32 = 3.1 * REM;
/// A strip button's side, 2.2 rem.
pub const BUTTON: f32 = 2.2 * REM;

/// What a click on the strip did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StripClicks {
    /// The chat button.
    pub chat: bool,
    /// The online-list button.
    pub online: bool,
}

/// The accessible name and tooltip of the chat button.
pub const CHAT_TITLE: &str = "Chat";
/// The accessible name and tooltip of the online button.
pub const ONLINE_TITLE: &str = "Who is online";

fn hud_button(ui: &mut Ui, glyph: &str, title: &str, on: bool, unread: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(BUTTON, BUTTON), Sense::click());
    resp.widget_info(|| {
        let mut i = egui::WidgetInfo::labeled(egui::Role::Button, true, title);
        i.selected = Some(on);
        i
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fill = if on {
        SEGMENT_ON
    } else if resp.hovered() {
        pa_kit::HOVER_FILL
    } else {
        INSET
    };
    bevel_box(
        ui.painter(),
        rect,
        0.35 * REM,
        fill,
        BEVEL_TOP,
        BEVEL_BOTTOM,
    );
    let size = 22.0;
    look::paint_centered(
        ui,
        rect,
        glyph,
        size,
        if on { egui::Color32::WHITE } else { TEXT },
    );
    if unread {
        // `top: -4px; right: -4px` of the padding box, 0.5 rem + a 2 px ring.
        let c = Pos2::new(rect.right() - 5.0, rect.top() + 5.0);
        ui.painter().circle_filled(c, 7.0, BORDER);
        ui.painter().circle_filled(c, 5.0, HIGHLIGHT);
    }
    resp.on_hover_text(title)
}

/// Draws the strip and reports which buttons were clicked.
pub fn show_strip(
    ctx: &Context,
    dock_l: f32,
    chat_open: bool,
    online_open: bool,
    unread: bool,
) -> StripClicks {
    let mut clicks = StripClicks::default();
    Area::new(Id::unique("pa-ui-hud/strip"))
        .order(Order::Middle)
        .anchor(Align2::LEFT_BOTTOM, vec2(0.5 * REM + dock_l, -0.5 * REM))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.x = 0.4 * REM;
            ui.horizontal(|ui| {
                clicks.chat = hud_button(ui, "\u{1F4AC}", CHAT_TITLE, chat_open, unread).clicked();
                clicks.online =
                    hud_button(ui, "\u{1F465}", ONLINE_TITLE, online_open, false).clicked();
            });
        });
    clicks
}
