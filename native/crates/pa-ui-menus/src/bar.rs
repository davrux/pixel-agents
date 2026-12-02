//! The menu bar (UI-27) and the ☰ panel (UI-30) and the zone quick-travel list (UI-31).
//!
//! The bar is `#pa-menubar`: fixed, top 0.6 rem, left `0.75 rem + dockL`, right `0.75 rem + dockR +
//! sidePanelW`. Order (ui.md 3.9): Audio, mic, Mumble, Matrix, divider, Zone, Space, Assets,
//! spacer, update chip, status line, ☰, developer tools, close. Space and Assets are hidden while
//! the toolbar is collapsed. Audio, Matrix and Mumble are buttons the bar owns but panels other
//! crates draw: Audio is a popover id the host reads from `MenuState::open`, Matrix and Mumble are
//! docked windows that neither close menus nor are closed by them.

use egui::{Align, Color32, Pos2, Rect, Sense, Stroke, Ui, vec2};
use pa_kit::tokens::*;
use pa_kit::{MenuRowKind, chip, menurow, menurow_kind};
use pa_scene::SceneView;
use pa_shared::zones::switcher_label;

use crate::Popover;
use crate::look::paint_centered;
use crate::space::Who;
use egui::Response;

/// What the host tells the bar each frame (everything the bar shows that the scene does not know).
#[derive(Debug, Clone, Default)]
pub struct BarInfo {
    /// Running in the desktop app: Mumble, developer tools and close appear.
    pub desktop: bool,
    /// A call is connected: the Audio dot is live and the mic button appears.
    pub call_connected: bool,
    /// The microphone is muted.
    pub mic_muted: bool,
    /// Microphone level 0..=1 for the equaliser.
    pub mic_level: f32,
    /// Mumble is supported (desktop).
    pub mumble_supported: bool,
    /// `matrixIdentity() !== null`: Matrix is enabled, else it reads `Connecting…`.
    pub matrix_ready: bool,
    /// Unread Matrix messages (`99+` cap, hidden at 0).
    pub matrix_unread: u32,
    /// The version-gate chip text, when raised.
    pub update_chip: Option<String>,
    /// Width of the left docked window.
    pub dock_l: f32,
    /// Width of the right docked window.
    pub dock_r: f32,
    /// Width of the open side panel.
    pub side_panel_w: f32,
}

/// Buttons that are not popovers: the host acts on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarAction {
    /// The mic button.
    Mic,
    /// `🎧 Mumble`: toggles the docked window.
    Mumble,
    /// `✉ Matrix`: toggles the docked window.
    Matrix,
    /// The update chip (version gate).
    UpdateChip,
    /// `🛠`.
    DevTools,
    /// `✕` (close app).
    Close,
}

/// A click on the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarClick {
    Toggle(Popover),
    Menu,
    Act(BarAction),
}

/// `99+` cap of the unread badge.
pub fn badge_text(n: u32) -> String {
    if n > 99 {
        "99+".to_owned()
    } else {
        n.to_string()
    }
}

/// The Matrix button's tooltip (and accessible name's detail).
pub fn matrix_title(ready: bool) -> &'static str {
    if ready {
        "Matrix chat"
    } else {
        "Connecting\u{2026}"
    }
}

/// The mic button's title.
pub fn mic_title(muted: bool) -> &'static str {
    if muted {
        "Unmute your mic"
    } else {
        "Mute your mic"
    }
}

/// What follows a bar button's label, inside the button.
#[derive(Clone, Copy, PartialEq)]
enum Tail {
    None,
    /// `.pa-dot`: the call's status dot (live or not).
    Dot(bool),
    /// `.caret`: the `▾` of the zone switcher.
    Caret,
}

/// How one bar button is drawn.
struct BarBtn<'a> {
    icon: &'a str,
    label: &'a str,
    tail: Tail,
    /// The accessible name (what the button is called, not what is drawn).
    name: &'a str,
    tooltip: &'a str,
    /// `.active`: white text and the green bar under the button.
    active: bool,
    /// Horizontal padding, 0.8 rem (0.7 rem for `☰`).
    pad_x: f32,
    /// `min-width` (2.9 rem for `☰`).
    min_w: f32,
    /// `.pa-close`: reddens on hover.
    close: bool,
}

impl<'a> BarBtn<'a> {
    fn new(icon: &'a str, label: &'a str, name: &'a str) -> BarBtn<'a> {
        BarBtn {
            icon,
            label,
            tail: Tail::None,
            name,
            tooltip: "",
            active: false,
            pad_x: 0.8 * REM,
            min_w: 0.0,
            close: false,
        }
    }
}

const BTN_FONT: f32 = 1.05 * REM;
const BTN_GAP: f32 = 0.45 * REM;

/// The outer width [`bar_btn`] gives this button: the bar is laid out as a whole (see
/// [`flex`]), so every width is known before anything is drawn.
fn bar_btn_width(ui: &Ui, b: &BarBtn<'_>) -> f32 {
    let host = pa_kit::TextHost::of(ui.ctx());
    let width = |text: &str, size: f32| {
        host.layout(
            ui.ctx(),
            &pa_kit::RichText::plain(text),
            size,
            size.round(),
            TEXT,
            None,
            pa_text::Align::Start,
        )
        .size()
        .0
    };
    let mut content = width(b.icon, BTN_FONT);
    if !b.label.is_empty() {
        content += BTN_GAP + width(b.label, BTN_FONT);
    }
    match b.tail {
        Tail::Dot(_) => content += BTN_GAP + 0.5 * REM,
        Tail::Caret => content += BTN_GAP + width("\u{25be}", 0.8 * REM),
        Tail::None => {}
    }
    (content.ceil() + 2.0 * (b.pad_x + BORDER_WIDTH)).max(b.min_w)
}

/// `.pa-btn` as `mkBarBtn` builds it: an `.ico` span, 0.45 rem of gap, the label, and whatever
/// follows it, in a 45 px bevelled button (1.05 rem type, padding 0.5 by 0.8 rem, radius
/// 0.45 rem). The icon and the label are separate boxes in the original, which is why the gap
/// between them is a number and not a space character.
fn bar_btn(ui: &mut Ui, b: &BarBtn<'_>) -> Response {
    const FONT: f32 = BTN_FONT;
    const GAP: f32 = BTN_GAP;
    let host = pa_kit::TextHost::of(ui.ctx());
    let enabled = ui.is_enabled();
    let shape = |text: &str, size: f32, color: Color32| {
        host.layout(
            ui.ctx(),
            &pa_kit::RichText::plain(text),
            size,
            size.round(),
            color,
            None,
            pa_text::Align::Start,
        )
    };
    let fade = |c: Color32| if enabled { c } else { c.gamma_multiply(0.5) };
    let text = fade(if b.active { Color32::WHITE } else { TEXT });
    let icon = shape(b.icon, FONT, text);
    let label = (!b.label.is_empty()).then(|| shape(b.label, FONT, text));
    let caret = (b.tail == Tail::Caret).then(|| {
        shape(
            "\u{25be}",
            0.8 * REM,
            fade(Color32::from_rgb(0x7f, 0x85, 0x9c)),
        )
    });
    let mut content = icon.size().0;
    if let Some(l) = &label {
        content += GAP + l.size().0;
    }
    match b.tail {
        Tail::Dot(_) => content += GAP + 0.5 * REM,
        Tail::Caret => content += GAP + caret.as_ref().map_or(0.0, |c| c.size().0),
        Tail::None => {}
    }
    let w = (content.ceil() + 2.0 * (b.pad_x + BORDER_WIDTH)).max(b.min_w);
    let h = FONT + REM + 2.0 * BORDER_WIDTH;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let (active, name) = (b.active, b.name);
    resp.widget_info(|| {
        let mut i = egui::WidgetInfo::labeled(egui::Role::Button, enabled, name);
        i.selected = Some(active);
        i
    });
    let hot = resp.hovered() && enabled;
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if b.close && hot {
            pa_kit::bevel_colored(p, rect, 0.45 * REM, DANGER, DANGER_TOP, DANGER_BOTTOM);
        } else {
            let fill = if hot { pa_kit::HOVER_FILL } else { RAISED };
            pa_kit::bevel(
                p,
                rect,
                0.45 * REM,
                if enabled {
                    fill
                } else {
                    fill.gamma_multiply(0.7)
                },
            );
        }
        let cy = rect.center().y;
        let mut x = rect.center().x - content / 2.0;
        let put = |l: &std::sync::Arc<pa_text::Layout>, x: &mut f32| {
            let (lw, lh) = l.size();
            host.paint(p, Pos2::new(*x, cy - lh / 2.0), l, None);
            *x += lw;
        };
        put(&icon, &mut x);
        if let Some(l) = &label {
            x += GAP;
            put(l, &mut x);
        }
        match b.tail {
            Tail::Dot(live) => {
                let c = Pos2::new(x + GAP + 0.25 * REM, cy);
                if live {
                    p.circle_filled(c, 8.0, LIVE_DARK.gamma_multiply(0.35));
                    p.circle_filled(c, 5.0, LIVE_DARK);
                } else {
                    p.circle_filled(c, 5.0, fade(Color32::from_rgb(0x52, 0x55, 0x56)));
                }
            }
            Tail::Caret => {
                if let Some(c) = &caret {
                    x += GAP;
                    put(c, &mut x);
                }
            }
            Tail::None => {}
        }
        if b.active {
            // `.pa-btn.active::after`: a 3 px green bar hanging from the bottom edge.
            p.rect_filled(
                Rect::from_min_max(
                    Pos2::new(rect.left() + 8.0 + BORDER_WIDTH, rect.bottom() - 2.0),
                    Pos2::new(rect.right() - 8.0 - BORDER_WIDTH, rect.bottom() + 1.0),
                ),
                2.0,
                LIVE,
            );
        }
    }
    if b.tooltip.is_empty() {
        resp
    } else {
        let tip = b.tooltip.to_owned();
        resp.on_hover_ui(move |ui| {
            pa_kit::house_label(ui, &tip, 17.0, TEXT);
        })
    }
}

const STATUS_PAD: egui::Vec2 = vec2(0.7 * REM, 0.4 * REM);
/// What is left of the status line when the bar has no room for it: its padding and its border.
const STATUS_MIN: f32 = 2.0 * (0.7 * REM + BORDER_WIDTH);

fn status_layout(ui: &Ui, text: &str) -> std::sync::Arc<pa_text::Layout> {
    pa_kit::TextHost::of(ui.ctx()).layout(
        ui.ctx(),
        &pa_kit::RichText::plain(text),
        0.85 * REM,
        (0.85 * REM).round(),
        MUTED,
        None,
        pa_text::Align::Start,
    )
}

/// The width the status line takes when there is room: its text, at most 16 rem.
fn status_width(ui: &Ui, text: &str) -> f32 {
    let (tw, _) = status_layout(ui, text).size();
    (tw.ceil() + STATUS_MIN).min(16.0 * REM)
}

/// The status line as the bar shows it (`#status` moved into the bar): a chip in the button look,
/// 0.85 rem in the muted colour, `width` wide. Narrower than its text it is `overflow:hidden`:
/// the text starts where it always does and is cut at the inside of the border, so the stub the
/// bar squeezes it down to still shows the first two letters.
fn status_chip(ui: &mut Ui, text: &str, width: f32) {
    let pad = STATUS_PAD;
    let host = pa_kit::TextHost::of(ui.ctx());
    let layout = status_layout(ui, text);
    let (_, th) = layout.size();
    // The line box is 24 px in the original (the middle dot comes from a taller fallback font).
    let (rect, resp) = ui.allocate_exact_size(
        vec2(width, 24.0 + 2.0 * (pad.y + BORDER_WIDTH)),
        Sense::hover(),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    if ui.is_rect_visible(rect) {
        pa_kit::bevel(ui.painter(), rect, 0.45 * REM, RAISED);
        let left = rect.left() + pad.x + BORDER_WIDTH;
        let clip = Rect::from_min_max(
            Pos2::new(left, rect.top()),
            Pos2::new(rect.right() - BORDER_WIDTH, rect.bottom()),
        );
        host.paint(
            &ui.painter().with_clip_rect(clip),
            Pos2::new(left, rect.center().y - th / 2.0),
            &layout,
            None,
        );
    }
}

/// The bar's row, resolved: `#pa-menubar` is a flex row, and what it does when its items do not
/// fit is the browser's flex algorithm, not a choice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Flex {
    /// Width of `.pa-spacer` (`flex:1`): whatever is left over, 0 when nothing is.
    pub spacer: f32,
    /// Width of the status line.
    pub status: f32,
    /// Width of `.pa-div`.
    pub divider: f32,
}

/// Width of `.pa-div` when there is room.
const DIVIDER: f32 = 2.0;

/// Resolves the row. `fixed` is everything that cannot give way: the buttons, the divider's
/// margins and every gap. With room to spare the spacer takes it, which is what puts the status
/// line and the buttons after it at the right end. Short of room, only the two items whose
/// content may be cut give way, each in proportion to its width: the status line (down to its
/// padding and border) and the divider (down to nothing). Once both are gone the row is simply
/// wider than the bar and runs on to the right, over the docked window there; nothing wraps and
/// nothing overlaps. Measured in the original at 840 px and 570 px of bar: status 32.0, divider
/// 0.0, spacer 0.0, the last button ending 180 and 450 px past the bar's right edge.
pub(crate) fn flex(avail: f32, fixed: f32, status: Option<f32>) -> Flex {
    let status_content = status.map_or(0.0, |w| (w - STATUS_MIN).max(0.0));
    let status_min = status.map_or(0.0, |_| STATUS_MIN);
    let natural = fixed + status_min + status_content + DIVIDER;
    let give = status_content + DIVIDER;
    let keep = 1.0 - ((natural - avail).max(0.0) / give).min(1.0);
    Flex {
        spacer: (avail - natural).max(0.0),
        status: status_min + status_content * keep,
        divider: DIVIDER * keep,
    }
}

/// Draws the bar contents; returns the clicks and the bar's rect.
pub(crate) fn draw_bar(
    ui: &mut Ui,
    view: &SceneView,
    open: Popover,
    bar: &BarInfo,
    collapsed: bool,
) -> Vec<BarClick> {
    // `#pa-menubar{display:flex;align-items:center;gap:0.55rem}`.
    const GAP: f32 = 0.55 * REM;
    /// `.pa-div{margin:0 0.1rem}`.
    const DIV_MARGIN: f32 = 0.1 * REM;
    let mut out = Vec::new();
    let who = Who::of(view);
    let zone_label = if view.zones.is_empty() {
        "Zone".to_owned()
    } else {
        switcher_label(&view.zones, &view.zone).to_owned()
    };
    let zone_name = format!("\u{1f6aa} {zone_label} \u{25be}");
    let menu_active = matches!(open, Popover::Menu | Popover::Settings | Popover::Help);

    // Every item of the row, in the order `createHud` appends them.
    let audio = BarBtn {
        tail: Tail::Dot(bar.call_connected),
        active: open == Popover::Audio,
        ..BarBtn::new("\u{1f50a}", "Audio", "\u{1f50a} Audio")
    };
    let mic = bar.call_connected.then(|| BarBtn {
        tooltip: mic_title(bar.mic_muted),
        ..BarBtn::new("\u{1f3a4}", "", mic_title(bar.mic_muted))
    });
    let mumble = bar
        .mumble_supported
        .then(|| BarBtn::new("\u{1f3a7}", "Mumble", "\u{1f3a7} Mumble"));
    let matrix = BarBtn {
        tooltip: matrix_title(bar.matrix_ready),
        ..BarBtn::new("\u{2709}", "Matrix", matrix_title(bar.matrix_ready))
    };
    let zone = BarBtn {
        tail: Tail::Caret,
        active: open == Popover::Zones,
        ..BarBtn::new("\u{1f6aa}", &zone_label, &zone_name)
    };
    let space = (!collapsed).then(|| BarBtn {
        active: open == Popover::Space,
        ..BarBtn::new("\u{1f310}", "Space", "\u{1f310} Space")
    });
    let assets = (!collapsed && who.assets_admin()).then(|| BarBtn {
        active: open == Popover::Assets,
        ..BarBtn::new("\u{1f3a8}", "Assets", "\u{1f3a8} Assets")
    });
    let status = (!view.status.is_empty()).then(|| status_width(ui, &view.status));
    let menu = BarBtn {
        tooltip: "Menu",
        active: menu_active,
        pad_x: 0.7 * REM,
        min_w: 2.9 * REM,
        ..BarBtn::new("\u{2630}", "", "Menu")
    };
    let devtools = bar.desktop.then(|| BarBtn {
        tooltip: "Toggle developer tools",
        ..BarBtn::new("\u{1f6e0}", "", "Toggle developer tools")
    });
    let close = bar.desktop.then(|| BarBtn {
        tooltip: "Close app",
        close: true,
        ..BarBtn::new("\u{2715}", "", "Close app")
    });

    // What cannot give way: the buttons, the update chip, the divider's margins and one gap
    // between every two neighbours (the divider, the spacer and the status line are neighbours
    // too, whatever width they end up with).
    let buttons = [
        Some(&audio),
        mic.as_ref(),
        mumble.as_ref(),
        Some(&matrix),
        Some(&zone),
        space.as_ref(),
        assets.as_ref(),
        Some(&menu),
        devtools.as_ref(),
        close.as_ref(),
    ];
    let update_w = bar.update_chip.as_deref().map(|t| update_chip_width(ui, t));
    let items = buttons.iter().flatten().count()
        + 2 // the divider and the spacer
        + usize::from(update_w.is_some())
        + usize::from(status.is_some());
    let fixed = buttons
        .iter()
        .flatten()
        .map(|b| bar_btn_width(ui, b))
        .sum::<f32>()
        + update_w.unwrap_or(0.0)
        + 2.0 * DIV_MARGIN
        + GAP * (items - 1) as f32;
    let row = flex(ui.available_width(), fixed, status);

    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 46.0),
        egui::Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing = vec2(GAP, 0.0);
            if bar_btn(ui, &audio).clicked() {
                out.push(BarClick::Toggle(Popover::Audio));
            }
            if let Some(b) = &mic {
                let r = bar_btn(ui, b);
                paint_equaliser(ui, r.rect, bar.mic_level, bar.mic_muted);
                if r.clicked() {
                    out.push(BarClick::Act(BarAction::Mic));
                }
            }
            if let Some(b) = &mumble
                && bar_btn(ui, b).clicked()
            {
                out.push(BarClick::Act(BarAction::Mumble));
            }
            ui.add_enabled_ui(bar.matrix_ready, |ui| {
                let r = bar_btn(ui, &matrix);
                if bar.matrix_unread > 0 {
                    paint_badge(ui, r.rect, &badge_text(bar.matrix_unread));
                }
                if r.clicked() {
                    out.push(BarClick::Act(BarAction::Matrix));
                }
            });
            // `.pa-div`: 2 px of `#37342f` with a dark line on its left, 1.9 rem tall, 0.1 rem of
            // margin on each side. It is one of the two items that give way (see `flex`).
            ui.add_space(DIV_MARGIN);
            let (d, _) = ui.allocate_exact_size(vec2(row.divider, 1.9 * REM), Sense::hover());
            if row.divider > 0.0 {
                ui.painter().rect_filled(d, 1.0, SEGMENT_ON);
                ui.painter().rect_filled(
                    Rect::from_min_size(d.min, vec2(row.divider.min(1.0), d.height())),
                    0.0,
                    BORDER,
                );
            }
            ui.add_space(DIV_MARGIN);
            if bar_btn(ui, &zone).clicked() {
                out.push(BarClick::Toggle(Popover::Zones));
            }
            if let Some(b) = &space
                && bar_btn(ui, b).clicked()
            {
                out.push(BarClick::Toggle(Popover::Space));
            }
            if let Some(b) = &assets
                && bar_btn(ui, b).clicked()
            {
                out.push(BarClick::Toggle(Popover::Assets));
            }
            // `.pa-spacer`: an item like any other, so it has a gap on each side even at no
            // width (the one before it is already behind the cursor).
            ui.add_space(row.spacer + GAP);
            if let Some(t) = &bar.update_chip
                && chip(ui, t).clicked()
            {
                out.push(BarClick::Act(BarAction::UpdateChip));
            }
            if status.is_some() {
                status_chip(ui, &view.status, row.status);
            }
            if bar_btn(ui, &menu).clicked() {
                out.push(BarClick::Menu);
            }
            if let Some(b) = &devtools
                && bar_btn(ui, b).clicked()
            {
                out.push(BarClick::Act(BarAction::DevTools));
            }
            if let Some(b) = &close
                && bar_btn(ui, b).clicked()
            {
                out.push(BarClick::Act(BarAction::Close));
            }
        },
    );
    out
}

/// The outer width `pa_kit::chip` gives the update chip (`.pa-chip`: 17 px type, 0.75 rem of
/// padding on each side).
fn update_chip_width(ui: &Ui, text: &str) -> f32 {
    let (tw, _) = pa_kit::TextHost::of(ui.ctx())
        .layout(
            ui.ctx(),
            &pa_kit::RichText::plain(text),
            17.0,
            17.0,
            MUTED,
            None,
            pa_text::Align::Start,
        )
        .size();
    tw.ceil() + 2.0 * (0.75 * REM + BORDER_WIDTH)
}

fn paint_badge(ui: &Ui, rect: Rect, text: &str) {
    let w = (text.chars().count() as f32 * 9.0 + 10.0).max(20.0);
    let r = Rect::from_min_size(
        Pos2::new(rect.right() - w + 4.0, rect.top() - 6.0),
        vec2(w, 18.0),
    );
    ui.painter().rect_filled(r, 9.0, PRIMARY);
    ui.painter()
        .rect_stroke(r, 9.0, Stroke::new(2.0, BORDER), egui::StrokeKind::Inside);
    paint_centered(ui, r, text, 14.0, Color32::WHITE);
}

/// Five bars fed by the mic level; a muted mic gets the red circle-and-slash.
fn paint_equaliser(ui: &Ui, rect: Rect, level: f32, muted: bool) {
    let p = ui.painter();
    let level = level.clamp(0.0, 1.0);
    let base = rect.bottom() - 4.0;
    for i in 0..5 {
        // A fixed shape scaled by the level, so the bars read as an equaliser and not a ramp.
        let shape = [0.5, 0.8, 1.0, 0.7, 0.45][i];
        let h = 2.0 + 10.0 * level * shape;
        let x = rect.left() + 8.0 + i as f32 * 5.0;
        p.rect_filled(
            Rect::from_min_max(Pos2::new(x, base - h), Pos2::new(x + 3.0, base)),
            0.0,
            LIVE,
        );
    }
    if muted {
        let c = rect.center();
        let s = Stroke::new(2.5, PRIMARY_TOP);
        p.circle_stroke(c, 13.0, s);
        p.line_segment([c + vec2(-9.0, 9.0), c + vec2(9.0, -9.0)], s);
    }
}

/// `.pa-whoami .admin`: the small red badge beside an admin's name.
fn admin_badge(ui: &mut Ui) {
    let host = pa_kit::TextHost::of(ui.ctx());
    let text = "\u{2605} Admin";
    let layout = host.layout(
        ui.ctx(),
        &pa_kit::RichText {
            spans: vec![pa_text::Span {
                text: text.to_owned(),
                style: pa_text::SpanStyle {
                    bold: true,
                    ..pa_text::SpanStyle::default()
                },
            }],
        },
        0.78 * REM,
        18.0,
        Color32::WHITE,
        None,
        pa_text::Align::Start,
    );
    let (tw, th) = layout.size();
    let (rect, resp) = ui.allocate_exact_size(
        vec2(tw.ceil() + 2.0 * (0.4 * REM + BORDER_WIDTH), 24.0),
        Sense::hover(),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    if ui.is_rect_visible(rect) {
        pa_kit::bevel_colored(
            ui.painter(),
            rect,
            0.3 * REM,
            PRIMARY,
            PRIMARY_TOP,
            PRIMARY_BOTTOM,
        );
        host.paint(
            ui.painter(),
            Pos2::new(rect.center().x - tw / 2.0, rect.center().y - th / 2.0),
            &layout,
            None,
        );
    }
}

/// A click in the ☰ panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuClick {
    Space,
    Assets,
    Settings,
    Help,
    Admin,
    LogOut,
    Collapse,
}

/// The ☰ panel body (`:3258-3318`).
pub(crate) fn draw_menu(ui: &mut Ui, view: &SceneView, collapsed: bool) -> Vec<MenuClick> {
    let mut out = Vec::new();
    let who = Who::of(view);
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    if !who.user_id.is_empty() {
        // `.pa-whoami`: the display name (1.15 rem, bold) with the admin badge beside it, the
        // `@handle` under it, and a rule closing the block.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.5 * REM, 0.0);
            let name = if who.username.is_empty() {
                &who.user_id
            } else {
                &who.username
            };
            let mut sink = Vec::new();
            pa_kit::user_text_ext(
                ui,
                &pa_kit::RichText {
                    spans: vec![pa_text::Span {
                        text: name.clone(),
                        style: pa_text::SpanStyle {
                            bold: true,
                            ..pa_text::SpanStyle::default()
                        },
                    }],
                },
                &pa_kit::UserTextOpts {
                    size: 1.15 * REM,
                    line_height: 24.0,
                    color: TEXT_BRIGHT,
                    wrap: false,
                    selectable: false,
                    ..pa_kit::UserTextOpts::default()
                },
                &mut sink,
            );
            if who.is_admin {
                admin_badge(ui);
            }
        });
        ui.add_space(0.15 * REM);
        let mut sink = Vec::new();
        pa_kit::user_text_ext(
            ui,
            &pa_kit::RichText::plain(format!("@{}", who.user_id)),
            &pa_kit::UserTextOpts {
                size: 0.85 * REM,
                line_height: 17.0,
                color: DIM,
                wrap: false,
                selectable: false,
                ..pa_kit::UserTextOpts::default()
            },
            &mut sink,
        );
        ui.add_space(0.7 * REM);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(r, 0.0, pa_kit::SEPARATOR);
        ui.add_space(0.7 * REM);
    }
    if collapsed {
        if menurow(ui, "\u{1f310} Space", Some("Zones")).clicked() {
            out.push(MenuClick::Space);
        }
        if who.assets_admin()
            && menurow(ui, "\u{1f3a8} Assets", Some("Chars \u{b7} Furniture")).clicked()
        {
            out.push(MenuClick::Assets);
        }
    }
    if menurow(ui, "\u{2699} Settings", None).clicked() {
        out.push(MenuClick::Settings);
    }
    if menurow(ui, "\u{2753} Help", None).clicked() {
        out.push(MenuClick::Help);
    }
    if who.is_admin && menurow(ui, "\u{1f6e1} Admin site", None).clicked() {
        out.push(MenuClick::Admin);
    }
    if !who.user_id.is_empty()
        && menurow_kind(ui, "\u{1f6aa} Log out", None, MenuRowKind::Danger).clicked()
    {
        out.push(MenuClick::LogOut);
    }
    // The rule before the toolbar switch: 1 px, 0.6 rem below it (the row above brings its own).
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, pa_kit::SEPARATOR);
    ui.add_space(0.6 * REM);
    let (label, sub) = if collapsed {
        ("\u{25a4} Expand toolbar", "show all buttons")
    } else {
        ("\u{25a4} Collapse toolbar", "tools into \u{2630}")
    };
    if menurow(ui, label, Some(sub)).clicked() {
        out.push(MenuClick::Collapse);
    }
    out
}

/// The zone quick-travel list: `🚪 <label>`, the current zone highlighted with `● here`, the others
/// `Go`. Returns the zone to travel to.
pub(crate) fn draw_zone_list(ui: &mut Ui, view: &SceneView) -> Option<String> {
    let mut go = None;
    ui.spacing_mut().item_spacing.y = 4.0;
    for z in &view.zones {
        let here = z.id == view.zone;
        let label = format!("\u{1f6aa} {}", z.label);
        let kind = if here {
            MenuRowKind::Here
        } else {
            MenuRowKind::Normal
        };
        let sub = if here { "\u{25cf} here" } else { "Go" };
        if menurow_kind(ui, &label, Some(sub), kind).clicked() && !here {
            go = Some(z.id.clone());
        }
    }
    go
}

#[cfg(test)]
mod flex_tests {
    use super::*;

    /// The numbers of the original's bar at 1600 px with windows docked on both sides (measured
    /// with `native/scripts/ui-compare.sh --reference bar-tight bar-squeezed`): ten buttons
    /// (906.5 px), the divider's margins and twelve gaps, and a status line 150 px wide.
    const FIXED: f32 = 906.5 + 4.0 + 12.0 * 11.0;
    const STATUS: f32 = 150.0;

    #[test]
    fn with_room_to_spare_the_spacer_takes_it_and_nothing_shrinks() {
        let natural = FIXED + STATUS + DIVIDER;
        let f = flex(natural + 300.0, FIXED, Some(STATUS));
        assert_eq!(
            f,
            Flex {
                spacer: 300.0,
                status: STATUS,
                divider: DIVIDER
            }
        );
        assert_eq!(flex(natural, FIXED, Some(STATUS)).spacer, 0.0);
    }

    #[test]
    fn short_of_room_the_status_line_and_the_divider_give_way_together() {
        let natural = FIXED + STATUS + DIVIDER;
        // Half of what can give is asked for: each keeps half of its content.
        let give = STATUS - STATUS_MIN + DIVIDER;
        let f = flex(natural - give / 2.0, FIXED, Some(STATUS));
        assert_eq!(f.spacer, 0.0);
        assert!((f.status - (STATUS_MIN + (STATUS - STATUS_MIN) / 2.0)).abs() < 1e-3);
        assert!((f.divider - DIVIDER / 2.0).abs() < 1e-3);
    }

    #[test]
    fn with_no_room_at_all_the_status_line_is_its_padding_and_the_row_runs_on() {
        // 840 px and 570 px of bar, the two measured cases: status 32.0, divider 0.0.
        for avail in [840.0, 570.0] {
            let f = flex(avail, FIXED, Some(STATUS));
            assert_eq!(
                f,
                Flex {
                    spacer: 0.0,
                    status: STATUS_MIN,
                    divider: 0.0
                },
                "at {avail}"
            );
        }
        assert_eq!(STATUS_MIN, 32.0);
    }

    #[test]
    fn without_a_status_line_only_the_divider_gives_way() {
        let f = flex(100.0, FIXED, None);
        assert_eq!((f.status, f.divider, f.spacer), (0.0, 0.0, 0.0));
        let f = flex(FIXED + DIVIDER + 50.0, FIXED, None);
        assert_eq!((f.status, f.divider, f.spacer), (0.0, DIVIDER, 50.0));
    }
}
