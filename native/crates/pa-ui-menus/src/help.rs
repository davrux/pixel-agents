//! The Controls panel (UI-36): fixed content, ported verbatim from `renderHelpPanel`
//! (`OfficeScene.ts:3339-3443`). `tests/fixtures/ui-menus.json` is that table as the TypeScript
//! itself wrote it (oracle `native/oracle/pa-ui-menus`), and a test compares this one to it.
//! A native build that adds or removes a binding edits this table in the same change.

use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2, vec2};
use pa_kit::tokens::*;
use pa_kit::{RichText, TextHost};

/// One section: its title and its `(key, description)` rows.
pub type Section = (&'static str, &'static [(&'static str, &'static str)]);

/// The table, in order.
pub const SECTIONS: &[Section] = &[
    (
        "Move & camera",
        &[
            (
                "W A S D / Arrows",
                "Move \u{2014} or throttle, brake and steer while driving",
            ),
            ("Left-click floor", "Walk there"),
            ("Left-click chair / bench", "Sit down"),
            ("C", "Sit / stand (in place)"),
            ("E", "Get in or out of a car (on a race track)"),
            (
                "/race",
                "Start a race for everyone in a car \u{2014} add easy, medium or hard",
            ),
            ("/race stop", "Call a running race off"),
            (
                "Click an avatar",
                "Select it (tooltip) \u{2014} hover works too",
            ),
            ("Mouse wheel", "Zoom"),
            ("Drag (empty space)", "Pan the camera"),
            (
                "F8",
                "Toggle the performance overlay (FPS, frame time, textures)",
            ),
        ],
    ),
    (
        "Chat",
        &[
            ("Enter", "Focus chat, then send (cursor stays)"),
            ("Esc", "Leave the chat field"),
            ("\u{2191} / \u{2193} (in chat)", "Browse your last messages"),
            ("Tab (in chat)", "Autocomplete a /command"),
            ("/help", "List every chat command"),
        ],
    ),
    (
        "Zones & travel",
        &[
            ("Walk onto a door / beam pad", "Choose a destination zone"),
            ("\u{1f6aa} zone name (top bar)", "Jump straight to any zone"),
            (
                "\u{1f310} Space \u{2192} Zones",
                "Create a zone, or travel to any of them",
            ),
            (
                "\u{270e} / \u{1f43e} / \u{2715} (zone admin)",
                "Rename, pick which pets spawn, or delete a zone",
            ),
            (
                "\u{1f4cd} Set arrival point",
                "Where new arrivals land in this zone (zone admin)",
            ),
            (
                "\u{2699} next to your zone",
                "Privacy, access list, invites, entry password",
            ),
            (
                "\u{1f464} next to your zone",
                "Grant or revoke zone-admins (its map, arrival point and pets)",
            ),
            (
                "A zone's map",
                "Drawn in Tiled and pushed to the server \u{2014} there is no in-game editor",
            ),
        ],
    ),
    (
        "Voice",
        &[
            (
                "\u{1f50a} Audio (top bar)",
                "Proximity voice \u{2014} louder the closer someone stands",
            ),
            ("M", "Mute / unmute your mic (while in voice)"),
            (
                "\u{1f3a7} Mumble (desktop app)",
                "A separate, persistent cross-zone voice channel",
            ),
        ],
    ),
    (
        "Conferencing & meetings",
        &[
            (
                "Click a conference monitor",
                "Join a video call (mic / cam / screen-share); click again to leave",
            ),
            (
                "Click a meeting-room kiosk",
                "Create your own room with a shareable link \u{2014} works without an account",
            ),
        ],
    ),
    (
        "Arcade",
        &[
            (
                "Click a cabinet",
                "Pick a game to play; some support a multiplayer lobby",
            ),
            ("Your progress", "Saves automatically, per game"),
        ],
    ),
    (
        "Your account",
        &[
            (
                "\u{2630} \u{2192} Settings",
                "Display name, password, agent token",
            ),
            (
                "\u{2728} Create / \u{270f} Edit",
                "Your own avatar \u{2014} or start from a shared template",
            ),
            (
                "Sound / volume / labels",
                "Notification and display preferences",
            ),
        ],
    ),
    (
        "Menu (\u{2630})",
        &[
            (
                "\u{2699} Settings \u{b7} \u{2753} Help",
                "This panel and your account settings",
            ),
            ("\u{1f6e1} Admin site", "Global admins only"),
            (
                "\u{1f3a8} Assets",
                "Edit the shared character & furniture galleries (admins)",
            ),
            ("\u{1f6aa} Log out", ""),
            (
                "\u{25a4} Collapse toolbar",
                "Tucks Space / Assets into \u{2630} on a small screen",
            ),
        ],
    ),
];

/// Width of the key column (9.5 rem).
pub const KEY_COLUMN: f32 = 9.5 * REM;
/// The gap between the two columns (0.6 rem).
const COLUMN_GAP: f32 = 0.6 * REM;
/// `padding:0.32rem 0.1rem` of a row.
const ROW_PAD: Vec2 = vec2(0.1 * REM, 0.32 * REM);
/// The type size of a row (0.95 rem); a line of FS Pixel Sans is as tall as that.
const ROW_FONT: f32 = 19.0;
/// `0.72rem`, the size of a group label.
const GROUP_FONT: f32 = 14.4;
/// The `<span>` description colour, `#d7d9da`.
const DESCRIPTION: Color32 = Color32::from_rgb(0xd7, 0xd9, 0xda);

/// The help panel (`Controls`).
pub struct HelpPanel;

impl HelpPanel {
    /// Draws every section: an uppercase group label (`.grouplbl`), then a `<kbd>` (link colour)
    /// and a description in a 9.5 rem / 1fr grid, a one-pixel rule under every row. Every row has
    /// the height of its lines alone: the original's rows holding an emoji are a few pixels taller
    /// only because the fallback font's line box is.
    pub fn show(ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let host = TextHost::of(ui.ctx());
        for (title, rows) in SECTIONS {
            // `margin:0.7rem 0.15rem 0.25rem`.
            ui.add_space(0.7 * REM);
            group_label(ui, &title.to_uppercase());
            ui.add_space(0.25 * REM);
            for (key, text) in *rows {
                let width = ui.available_width();
                let layout = |t: &str, color: Color32, w: f32| {
                    host.layout(
                        ui.ctx(),
                        &RichText::plain(t),
                        ROW_FONT,
                        ROW_FONT,
                        color,
                        Some(w),
                        pa_text::Align::Start,
                    )
                };
                let key_w = KEY_COLUMN;
                let text_w = (width - 2.0 * ROW_PAD.x - KEY_COLUMN - COLUMN_GAP).max(1.0);
                let k = layout(key, LINK, key_w);
                let d = layout(text, DESCRIPTION, text_w);
                let lines = k.size().1.max(d.size().1);
                let h = lines + 2.0 * ROW_PAD.y + 1.0;
                let (rect, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
                let top = rect.top() + ROW_PAD.y;
                let col = |x: f32, w: f32| Rect::from_min_size(Pos2::new(x, top), vec2(w, lines));
                crate::form::name_node(ui, col(rect.left() + ROW_PAD.x, key_w), key);
                crate::form::name_node(
                    ui,
                    col(rect.left() + ROW_PAD.x + KEY_COLUMN + COLUMN_GAP, text_w),
                    text,
                );
                host.paint(
                    ui.painter(),
                    Pos2::new(rect.left() + ROW_PAD.x, top),
                    &k,
                    None,
                );
                host.paint(
                    ui.painter(),
                    Pos2::new(rect.left() + ROW_PAD.x + KEY_COLUMN + COLUMN_GAP, top),
                    &d,
                    None,
                );
                // `border-bottom:1px solid #2c2a28`.
                ui.painter().rect_filled(
                    Rect::from_min_max(
                        Pos2::new(rect.left(), rect.bottom() - 1.0),
                        rect.right_bottom(),
                    ),
                    0.0,
                    pa_kit::SEPARATOR,
                );
            }
        }
    }
}

/// A group label: 0.72 rem, `letter-spacing:1px`, the dim colour, indented 0.15 rem, a 15 px box.
fn group_label(ui: &mut Ui, text: &str) {
    crate::form::spaced(ui, text, text, GROUP_FONT, 1.0, DIM, 0.15 * REM, 15.0);
}
