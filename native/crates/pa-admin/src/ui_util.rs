//! Small drawing helpers shared by the overlay and the embedded widgets.

use egui::{Color32, Response, Ui};
use pa_kit::{ButtonKind, btn};

use crate::chrome;

/// Text a user or the server wrote, 18 px, one line, shaped by pa-text (bidi, emoji).
pub fn server_text(ui: &mut Ui, text: &str, color: Color32) -> Response {
    chrome::text(ui, text, 18.0, color)
}

/// A `.pa-b` button that can be disabled.
pub fn button(ui: &mut Ui, text: &str, kind: ButtonKind, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| btn(ui, text, kind, false))
        .inner
}
