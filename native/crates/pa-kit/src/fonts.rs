//! Fonts and the egui style: FS Pixel Sans for egui's own text, the house visuals.

use egui::{Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};

use crate::tokens::*;

/// The bundled FS Pixel Sans (`client/public/fonts/FSPixelSansUnicode-Regular.ttf`).
pub const FS_PIXEL_SANS: &[u8] = include_bytes!("../assets/fonts/FSPixelSansUnicode-Regular.ttf");

/// A bundled colour-emoji subset (Noto Color Emoji, CBDT; OFL 1.1) for tests and snapshots. The
/// app bundles the full font itself and hands it to pa-text.
pub const TEST_EMOJI_SUBSET: &[u8] = include_bytes!("../assets/fonts/NotoColorEmoji.ttf");

/// `#073ba4`: the colour the browser fills a selection with in a text field of this skin.
const SELECTION_BG: Color32 = Color32::from_rgb(0x07, 0x3b, 0xa4);

/// Installs FS Pixel Sans as egui's proportional and monospace face (egui 0.37 ships no font, A10).
/// egui text is used only inside `TextEdit`; everything else goes through pa-text.
pub fn install_fonts(ctx: &Context, fs_pixel_sans: &'static [u8]) {
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert(
        FONT_FAMILY.to_owned(),
        std::sync::Arc::new(FontData::from_static(fs_pixel_sans)),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, FONT_FAMILY.to_owned());
    }
    ctx.set_fonts(fonts);
}

/// The house visuals and spacing on top of egui's dark theme.
pub fn install_style(ctx: &Context) {
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = Some(TEXT);
        // Popups and tooltips (the dropdown's list, a hover hint) take this: the raised-control
        // colour of `.pa-select option`, not the panel's.
        v.window_fill = INSET;
        v.panel_fill = SURFACE;
        v.extreme_bg_color = DEEP_INSET;
        v.faint_bg_color = RAISED;
        v.code_bg_color = DEEP_INSET;
        v.hyperlink_color = LINK;
        v.warn_fg_color = WARN;
        v.error_fg_color = Color32::from_rgb(0xe2, 0x58, 0x5a);
        v.window_stroke = Stroke::new(BORDER_WIDTH, BORDER);
        // A dropdown's list is a floating surface like every popover: panel radius, panel shadow.
        v.menu_corner_radius = egui::CornerRadius::from(0.35 * REM);
        v.popup_shadow = egui::Shadow {
            offset: [0, 12],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(140),
        };
        // The browser's own selection: dark blue behind white text, in every text field.
        v.selection.bg_fill = SELECTION_BG;
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        v.text_cursor.stroke = Stroke::new(2.0, TEXT);
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.bg_stroke = Stroke::new(BORDER_WIDTH, BORDER);
            w.fg_stroke = Stroke::new(1.0, TEXT);
            // A scroll bar's track and thumb take the widget radius: `border-radius:0.3rem`.
            w.corner_radius = egui::CornerRadius::from(0.3 * REM);
        }
        v.widgets.noninteractive.bg_fill = SURFACE;
        v.widgets.inactive.bg_fill = SEGMENT_ON;
        v.widgets.inactive.weak_bg_fill = RAISED;
        v.widgets.hovered.bg_fill = BEVEL_TOP;
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x2e, 0x2b, 0x28);
        v.widgets.active.bg_fill = BEVEL_TOP;
        v.widgets.active.weak_bg_fill = Color32::from_rgb(0x2e, 0x2b, 0x28);
        let s = &mut style.spacing;
        s.item_spacing = egui::vec2(8.0, 6.0);
        s.button_padding = egui::vec2(14.0, 8.0);
        // A tooltip or a dropdown list is a small box: 8 by 5 px around its content.
        s.menu_margin = egui::Margin::symmetric(8, 5);
        s.scroll.bar_width = 0.6 * REM;
        s.scroll.floating = false;
        s.scroll.foreground_color = false;
        let fam = FontFamily::Proportional;
        style.text_styles = [
            (TextStyle::Small, FontId::new(14.0, fam.clone())),
            (TextStyle::Body, FontId::new(19.0, fam.clone())),
            (TextStyle::Button, FontId::new(17.0, fam.clone())),
            (TextStyle::Heading, FontId::new(26.0, fam.clone())),
            (
                TextStyle::Monospace,
                FontId::new(18.0, FontFamily::Monospace),
            ),
        ]
        .into();
    });
}
