//! The house look on egui 0.37 (wave 2): CLAUDE.md tokens, fonts, every `.pa-*` class as a widget
//! function, the modal stack with `<dialog>` semantics, dialog primitives, docks, a virtualised
//! list, popovers, `user_text` (pa-text layouts painted as egui meshes), a text-field wrapper, the
//! intent plumbing, and the test harness constructor.
//!
//! Views are pure: `fn show(ui, &View, &mut State) -> Vec<Intent>`. Each UI crate defines its own
//! `Intent` enum with a `Kit(KitIntent)` variant for the effects listed here; only pa-app executes
//! intents.
//!
//! Strings: what the CODE wrote (labels, headings) is drawn by the house widgets, and what a USER or
//! a SERVER wrote goes through [`user_text`]. Both are shaped by pa-text (egui has no bidi, and no
//! emoji font); egui's own text layout is used only inside [`TextField`] (DEV-09).

mod controls;
pub mod dialogs;
mod dock;
mod draw;
mod fonts;
mod host;
mod modal;
mod pa_dialog;
mod popover;
pub mod testing;
mod text_field;
mod user_text;
mod vlist;
mod widgets;

pub use controls::{
    SelectLook, bevel, bevel_colored, checkbox, compact_btn, meter, mini_btn, select, select_item,
    slider, stretch_btn, switch, well,
};
pub use dialogs::{DialogKind, DialogOpts, DialogResult, FormField, Outcome};
pub use dock::{
    Dock, DockSpec, GRIP_WIDTH, MATRIX_DOCK, MAX_SHARE, MUMBLE_DOCK, dock_panel, dock_width,
    hud_gap,
};
pub use fonts::{FS_PIXEL_SANS, TEST_EMOJI_SUBSET, install_fonts, install_style};
pub use host::TextHost;
pub use modal::{BACKDROP, Modal, ModalId, ModalPolicy, ModalStack};
pub use pa_dialog::{
    PA_DIALOG_WIDTH, PaDialog, PaDialogButton, close_pa_dialog, open_pa_dialog, pa_dialog_open,
};
pub use pa_text::RichText;
pub use popover::{PopoverResult, place_popover, popover};
pub use text_field::{FieldLayout, FieldLook, TextField, input_box, truncate_utf16, utf16_len};
pub use user_text::{
    SelectionScope, UserTextOpts, house_label, house_paragraph, house_title, user_text,
    user_text_ext, user_text_in,
};
pub use vlist::{ESTIMATED_ROW_HEIGHT, VirtualList};
pub use widgets::{
    ButtonKind, CLOSE_GLYPH, DANGER_TEXT, ERROR_TEXT, HOVER_FILL, MenuRowKind, PRIMARY_HOVER,
    SEPARATOR, btn, btn_width, chip, chip_on, close_chip, icon_btn, list_row, menurow,
    menurow_kind, panel, scroll_panel, seg, seg_sized, thumb,
};

/// Effects a kit widget can ask pa-app for.
#[derive(Debug, Clone, PartialEq)]
pub enum KitIntent {
    /// Put text on the clipboard.
    Copy(String),
    /// Open an http(s) link externally.
    OpenLink(String),
    /// Request a repaint after this delay (ms).
    RepaintAfter(u32),
}

/// CLAUDE.md tokens (uponu.com palette). Non-CSS colour literals name the same hex.
pub mod tokens {
    use egui::Color32;

    /// `#1c1a19` window/panel surface.
    pub const SURFACE: Color32 = Color32::from_rgb(0x1c, 0x1a, 0x19);
    /// `#242220` raised.
    pub const RAISED: Color32 = Color32::from_rgb(0x24, 0x22, 0x20);
    /// `#262422` inset.
    pub const INSET: Color32 = Color32::from_rgb(0x26, 0x24, 0x22);
    /// `#141312` deep inset.
    pub const DEEP_INSET: Color32 = Color32::from_rgb(0x14, 0x13, 0x12);
    /// `#37342f` segment on.
    pub const SEGMENT_ON: Color32 = Color32::from_rgb(0x37, 0x34, 0x2f);
    /// `#0a0908` border (always 2 px).
    pub const BORDER: Color32 = Color32::from_rgb(0x0a, 0x09, 0x08);
    /// Border width.
    pub const BORDER_WIDTH: f32 = 2.0;
    /// `#4a4744` bevel top.
    pub const BEVEL_TOP: Color32 = Color32::from_rgb(0x4a, 0x47, 0x44);
    /// `#050505` bevel bottom.
    pub const BEVEL_BOTTOM: Color32 = Color32::from_rgb(0x05, 0x05, 0x05);
    /// `#292725` panel bevel top.
    pub const PANEL_BEVEL_TOP: Color32 = Color32::from_rgb(0x29, 0x27, 0x25);
    /// `#030303` panel bevel bottom.
    pub const PANEL_BEVEL_BOTTOM: Color32 = Color32::from_rgb(0x03, 0x03, 0x03);
    /// `#f1efec` text.
    pub const TEXT: Color32 = Color32::from_rgb(0xf1, 0xef, 0xec);
    /// `#f5f3f0` bright text.
    pub const TEXT_BRIGHT: Color32 = Color32::from_rgb(0xf5, 0xf3, 0xf0);
    /// `#adb0b2` muted.
    pub const MUTED: Color32 = Color32::from_rgb(0xad, 0xb0, 0xb2);
    /// `#818586` dim.
    pub const DIM: Color32 = Color32::from_rgb(0x81, 0x85, 0x86);
    /// `#4998c0` link.
    pub const LINK: Color32 = Color32::from_rgb(0x49, 0x98, 0xc0);
    /// `#c51a1b` primary (actions and "on" toggles).
    pub const PRIMARY: Color32 = Color32::from_rgb(0xc5, 0x1a, 0x1b);
    /// `#e2585a` primary inset top.
    pub const PRIMARY_TOP: Color32 = Color32::from_rgb(0xe2, 0x58, 0x5a);
    /// `#5c0f10` primary inset bottom.
    pub const PRIMARY_BOTTOM: Color32 = Color32::from_rgb(0x5c, 0x0f, 0x10);
    /// `#7c2634` danger.
    pub const DANGER: Color32 = Color32::from_rgb(0x7c, 0x26, 0x34);
    /// `#b34a5a` danger inset top.
    pub const DANGER_TOP: Color32 = Color32::from_rgb(0xb3, 0x4a, 0x5a);
    /// `#45111a` danger inset bottom.
    pub const DANGER_BOTTOM: Color32 = Color32::from_rgb(0x45, 0x11, 0x1a);
    /// `#a86a2e` warn.
    pub const WARN: Color32 = Color32::from_rgb(0xa8, 0x6a, 0x2e);
    /// `#7fbf6a` live (status indicators only, never a button).
    pub const LIVE: Color32 = Color32::from_rgb(0x7f, 0xbf, 0x6a);
    /// `#5aa348` live dark.
    pub const LIVE_DARK: Color32 = Color32::from_rgb(0x5a, 0xa3, 0x48);
    /// `#e7da00` highlight.
    pub const HIGHLIGHT: Color32 = Color32::from_rgb(0xe7, 0xda, 0x00);
    /// 1 rem in px (ui.md).
    pub const REM: f32 = 20.0;
    /// Button radius (0.35–0.45 rem).
    pub const BUTTON_RADIUS: f32 = 0.4 * REM;
    /// Panel radius (0.6 rem).
    pub const PANEL_RADIUS: f32 = 0.6 * REM;
    /// Font family name of FS Pixel Sans.
    pub const FONT_FAMILY: &str = "FS Pixel Sans";

    /// Every colour token by name (what the CLAUDE.md audit test walks).
    pub const ALL: &[(&str, Color32)] = &[
        ("SURFACE", SURFACE),
        ("RAISED", RAISED),
        ("INSET", INSET),
        ("DEEP_INSET", DEEP_INSET),
        ("SEGMENT_ON", SEGMENT_ON),
        ("BORDER", BORDER),
        ("BEVEL_TOP", BEVEL_TOP),
        ("BEVEL_BOTTOM", BEVEL_BOTTOM),
        ("PANEL_BEVEL_TOP", PANEL_BEVEL_TOP),
        ("PANEL_BEVEL_BOTTOM", PANEL_BEVEL_BOTTOM),
        ("TEXT", TEXT),
        ("TEXT_BRIGHT", TEXT_BRIGHT),
        ("MUTED", MUTED),
        ("DIM", DIM),
        ("LINK", LINK),
        ("PRIMARY", PRIMARY),
        ("PRIMARY_TOP", PRIMARY_TOP),
        ("PRIMARY_BOTTOM", PRIMARY_BOTTOM),
        ("DANGER", DANGER),
        ("DANGER_TOP", DANGER_TOP),
        ("DANGER_BOTTOM", DANGER_BOTTOM),
        ("WARN", WARN),
        ("LIVE", LIVE),
        ("LIVE_DARK", LIVE_DARK),
        ("HIGHLIGHT", HIGHLIGHT),
    ];
}

#[cfg(test)]
mod tests {
    #[test]
    fn tokens_match_claude_md() {
        use super::tokens::*;
        assert_eq!(SURFACE.to_hex(), "#1c1a19ff");
        assert_eq!(BORDER.to_hex(), "#0a0908ff");
        assert_eq!(PRIMARY.to_hex(), "#c51a1bff");
        assert_eq!(DANGER.to_hex(), "#7c2634ff");
        assert_eq!(BORDER_WIDTH, 2.0);
    }
}
