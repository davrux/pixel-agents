//! The full call window (CONFERENCE-100..109): head, stage (grid, focus, theatre), side panel
//! (chat, people), control bar, popovers (reactions, filters, devices), toast and reaction effects.
//! A pure view: it reads [`CallState`], keeps its own [`CallView`] and returns [`Intent`]s.

use std::collections::{HashMap, HashSet};

use egui::{Color32, Context, Id, Key, Order, Pos2, Rect, Response, Sense, Ui, Vec2, vec2};
use pa_conference::BgFilter;
use pa_kit::tokens::*;
use pa_kit::{KitIntent, RichText, house_label, user_text_ext};
use pa_text::SpanStyle;

use crate::Intent;
use crate::grid::{GRID_GAP, GRID_PAD, grid_cell};
use crate::skin;
use crate::state::{CHAT_LOG_CAP, CallState, HERO_MS, reaction_emoji, reaction_label};
use crate::tiles::{TexLookup, TileLook, draw_tile, draw_tile_look, put};

/// Dblclick ignored this long after the focusing click, seconds.
pub const DBLCLICK_GUARD_S: f64 = 0.7;
/// Theatre bar hides after this much pointer stillness, seconds.
pub const THEATRE_IDLE_S: f64 = 2.6;
/// The chat input's `maxlength`, UTF-16 units.
pub const CHAT_INPUT_MAX: usize = crate::CHAT_MAX_UTF16;

/// The nested layouts (CONFERENCE-101).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    /// All tiles.
    #[default]
    Grid,
    /// One tile big, the others in a filmstrip.
    Focus,
    /// The focused picture only, fullscreen.
    Theatre,
}

/// The side panel's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    /// Chat.
    Chat,
    /// People.
    People,
}

/// The popovers; at most one at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Popover {
    /// Devices.
    Devices,
    /// Reactions.
    React,
    /// Camera background.
    Filter,
}

/// View state of the call window.
#[derive(Debug, Clone, Default)]
pub struct CallView {
    /// Layout: grid, focus, theatre.
    pub layout: Layout,
    /// The focused tile key (`p:<identity>` / `s:<sid>`).
    pub focus: Option<String>,
    /// The filmstrip is hidden (`strip-collapsed`).
    pub strip_collapsed: bool,
    /// The side panel (closed at first, CONFERENCE-109).
    pub panel: Option<Panel>,
    /// The open popover.
    pub popover: Option<Popover>,
    /// Chat draft.
    pub draft: String,
    /// The window holds the OS fullscreen (theatre or the Full button).
    pub fullscreen: bool,
    /// Why background filters cannot run (None when they can): the picker disables its cards.
    pub filters_unavailable: Option<String>,
    /// A custom background image is stored (`bg-custom` otherwise captions `Pick…`).
    pub custom_stored: bool,
    /// A note under the filter grid (the filter notices of CONFERENCE-93/96 arrive as toasts; this
    /// is the picker's own line).
    pub filter_note: Option<String>,
    known_screens: HashSet<String>,
    focus_click_s: f64,
    last_move_s: f64,
    epoch: Option<u32>,
    vol_edit: HashMap<String, f32>,
    focus_chat: bool,
    bar_anchors: HashMap<&'static str, Rect>,
    bar_rect: Option<Rect>,
}

impl CallView {
    /// Leaving fullscreen by any route leaves theatre (CONFERENCE-104); the app calls this when the
    /// OS window left fullscreen on its own.
    pub fn on_fullscreen_lost(&mut self) {
        self.fullscreen = false;
        if self.layout == Layout::Theatre {
            self.layout = Layout::Focus;
        }
    }

    /// `resetStage`: toast and effects are state, the rest is the view's.
    fn reset(&mut self, out: &mut Vec<Intent>) {
        if self.fullscreen {
            out.push(Intent::Fullscreen(false));
        }
        self.layout = Layout::Grid;
        self.focus = None;
        self.known_screens.clear();
        self.popover = None;
        self.fullscreen = false;
        self.strip_collapsed = false;
    }

    /// One Esc pops exactly one level: popover, then theatre, then focus (CONFERENCE-101).
    pub fn escape(&mut self, out: &mut Vec<Intent>) {
        if self.popover.take().is_some() {
            return;
        }
        match self.layout {
            Layout::Theatre => self.set_layout(Layout::Focus, out),
            Layout::Focus => {
                self.layout = Layout::Grid;
                self.focus = None;
            }
            Layout::Grid => {}
        }
    }

    fn set_layout(&mut self, l: Layout, out: &mut Vec<Intent>) {
        let was = self.layout;
        self.layout = l;
        if l == Layout::Theatre && !self.fullscreen {
            self.fullscreen = true;
            out.push(Intent::Fullscreen(true));
        } else if was == Layout::Theatre && l != Layout::Theatre && self.fullscreen {
            self.fullscreen = false;
            out.push(Intent::Fullscreen(false));
        }
    }

    /// Focus bookkeeping against the current tiles (CONFERENCE-103, conference.md 4.9).
    fn sync(&mut self, state: &CallState, now_s: f64, out: &mut Vec<Intent>) {
        if self.epoch != Some(state.window_epoch) {
            self.epoch = Some(state.window_epoch);
            self.reset(out);
        }
        let keys: HashSet<&str> = state.tiles.iter().map(|t| t.key.as_str()).collect();
        // Pruned when a key disappears, so the same sid reappearing is auto-focused again.
        self.known_screens.retain(|k| keys.contains(k.as_str()));
        for t in state.tiles.iter().filter(|t| t.screen) {
            if self.known_screens.insert(t.key.clone()) {
                self.focus = Some(t.key.clone());
                if self.layout == Layout::Grid {
                    self.layout = Layout::Focus;
                }
                self.focus_click_s = now_s;
            }
        }
        if let Some(f) = &self.focus
            && !keys.contains(f.as_str())
        {
            // A focused tile that disappears falls back to another share, else the grid.
            let other = state.tiles.iter().find(|t| t.screen).map(|t| t.key.clone());
            match other {
                Some(k) => self.focus = Some(k),
                None => {
                    self.focus = None;
                    if self.layout != Layout::Grid {
                        let l = Layout::Grid;
                        self.set_layout(l, out);
                    }
                }
            }
        }
    }

    fn toggle_panel(&mut self, p: Panel) {
        if self.panel == Some(p) {
            self.panel = None;
        } else {
            self.panel = Some(p);
            if p == Panel::Chat {
                self.focus_chat = true;
            }
        }
    }

    fn toggle_pop(&mut self, p: Popover) {
        self.popover = if self.popover == Some(p) {
            None
        } else {
            Some(p)
        };
    }
}

/// The call window.
pub struct CallWindow;

/// `HH:MM` in the viewer's local time (CONFERENCE-61).
pub fn hhmm_local(epoch_ms: f64) -> String {
    jiff::Timestamp::from_millisecond(epoch_ms as i64)
        .map(|t| {
            t.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// The head: `padding:0.6rem 0.85rem`, the title, the people count, the status pushed to the right
/// and, for an area call, the minimise button.
const HEAD_H: f32 = 2.7 * REM;
/// The side panel, `--side-w`: 17 rem with its 2 px left border.
const SIDE_W: f32 = 17.0 * REM;
/// A bar button, `width:4.9rem;height:3.5rem`, and the gap and padding of the bar.
const BTN_W: f32 = 4.9 * REM;
const BTN_H: f32 = 3.5 * REM;
const BTN_GAP: f32 = 0.4 * REM;
const BAR_PAD: f32 = 0.6 * REM;
/// A text glyph (`⛶ ▦`) is `1.45rem` in the original, where the fallback font draws it about 0.67 of
/// that; the bundled symbol font draws it full size, so the size is scaled to the same picture.
const GLYPH: f32 = 1.15 * REM;
/// The filmstrip of the focus layout, `height:8.5rem`.
const STRIP_H: f32 = 8.5 * REM;
/// A popover sits this far above the bottom of the bar (`bottom:4.2rem`); in theatre it clears the
/// floating bar by half a rem.
const POP_LIFT: f32 = 4.2 * REM;

/// Where the bar and its rows of buttons are.
struct BarGeo {
    rect: Rect,
    /// The first button of each row sits at `(x, y)`; `count` buttons follow, `BTN_W + BTN_GAP` apart.
    rows: Vec<(Pos2, usize)>,
}

fn bar_geo(screen: Rect, theatre: bool, side_w: f32, n: usize) -> BarGeo {
    let step = BTN_W + BTN_GAP;
    let (outer_w, border) = if theatre {
        let avail = (screen.width() - side_w - 2.0 * REM).max(step);
        (avail, 2.0 * BORDER_WIDTH)
    } else {
        (screen.width(), 0.0)
    };
    let per_row =
        (((outer_w - border - 2.0 * BAR_PAD + BTN_GAP) / step).floor() as usize).clamp(1, n);
    let nrows = n.div_ceil(per_row);
    let widest = per_row.min(n);
    let (width, left) = if theatre {
        let w = widest as f32 * BTN_W + (widest as f32 - 1.0) * BTN_GAP + 2.0 * BAR_PAD + border;
        (w, screen.left() + (screen.width() - side_w - w) / 2.0)
    } else {
        (screen.width(), screen.left())
    };
    let height = if theatre { border } else { BORDER_WIDTH }
        + 2.0 * BAR_PAD
        + nrows as f32 * BTN_H
        + (nrows as f32 - 1.0) * BTN_GAP;
    let top = if theatre {
        screen.bottom() - REM - height
    } else {
        screen.bottom() - height
    };
    let rect = Rect::from_min_size(Pos2::new(left, top), vec2(width, height));
    let mut rows = Vec::new();
    let mut left_n = n;
    for r in 0..nrows {
        let k = left_n.min(per_row);
        left_n -= k;
        let row_w = k as f32 * BTN_W + (k as f32 - 1.0) * BTN_GAP;
        let x = rect.left() + (rect.width() - row_w) / 2.0;
        let y = rect.top() + BORDER_WIDTH + BAR_PAD + r as f32 * (BTN_H + BTN_GAP);
        rows.push((Pos2::new(x, y), k));
    }
    BarGeo { rect, rows }
}

fn head(ui: &mut Ui, rect: Rect, state: &CallState, view: &mut CallView, out: &mut Vec<Intent>) {
    let p = ui.painter();
    p.rect_filled(rect, 0.0, SURFACE);
    // `border-bottom:2px solid #0a0908; box-shadow: inset 0 -1px 0 #2c2a28`.
    p.rect_filled(
        Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 2.0), rect.max),
        0.0,
        BORDER,
    );
    p.rect_filled(
        Rect::from_min_max(
            Pos2::new(rect.left(), rect.bottom() - 3.0),
            Pos2::new(rect.right(), rect.bottom() - 2.0),
        ),
        0.0,
        skin::HAIRLINE,
    );
    let pad_x = 0.85 * REM;
    let mut right = rect.right() - pad_x;
    // The minimise button of an area call, `font:0.85rem; padding:0.3rem 0.5rem`.
    if matches!(state.active, Some(k) if k.source == pa_wire::CallSource::Tile) {
        let w = 0.85 * REM + 2.0 * 0.5 * REM + 2.0 * BORDER_WIDTH;
        let h = 1.5 * REM + 2.0 * BORDER_WIDTH;
        let r = Rect::from_min_size(
            Pos2::new(right - w, rect.top() + 0.6 * REM + 3.0),
            vec2(w, h),
        );
        let resp = skin::hit(ui, r, "min", "Minimize", true);
        skin::control(
            ui.painter(),
            r,
            0.35 * REM,
            if resp.hovered() { skin::HOVER } else { RAISED },
        );
        skin::text_centered(ui, r, "🗕", 0.85 * REM, TEXT);
        if resp.clicked() {
            out.push(Intent::Minimise);
            view.popover = None;
        }
        right = r.left() - 0.6 * REM;
    }
    let st = state.status();
    let col = match st {
        crate::state::Status::Error(_) => skin::ERROR,
        crate::state::Status::Disconnected => MUTED,
        _ => LIVE,
    };
    let status = st.text();
    let sw = skin::text_w(ui, &status, 0.85 * REM, false);
    skin::text(
        ui,
        Pos2::new(right - sw, rect.top() + 0.6 * REM + 2.5),
        &status,
        0.85 * REM,
        23.0,
        col,
        false,
    );
    // The title is the label of a monitor or a room, which a user wrote.
    let title = state.window_title();
    let tw = skin::lay(ui, &title, 1.2 * REM, 28.0, TEXT_BRIGHT, true)
        .size()
        .0;
    let tpos = Pos2::new(rect.left() + pad_x, rect.top() + 0.6 * REM);
    skin::put_user(
        ui,
        Rect::from_min_size(tpos, vec2(tw.ceil() + 1.0, 28.0)),
        &title,
        1.2 * REM,
        28.0,
        TEXT_BRIGHT,
        true,
    );
    let sub = state.subtitle();
    if !sub.is_empty() {
        skin::text(
            ui,
            Pos2::new(tpos.x + tw + 0.6 * REM, rect.top() + 0.6 * REM + 5.5),
            &sub,
            0.85 * REM,
            0.85 * REM,
            DIM,
            false,
        );
    }
}

/// One bar button: the fixed `4.9 x 3.5 rem` box, an icon in a `1.6 rem` square over a label.
struct BarButton<'a> {
    key: &'static str,
    icon: &'a str,
    /// A text glyph (`⛶`), which is drawn larger than a colour emoji.
    glyph: bool,
    label: &'a str,
    on: bool,
    off: bool,
    leave: bool,
    tip: &'a str,
}

fn bar_button(ui: &mut Ui, rect: Rect, b: &BarButton<'_>) -> Response {
    let name = format!("{} {}", b.icon, b.label);
    let r = skin::hit(ui, rect, b.key, &name, true);
    let p = ui.painter().clone();
    let hot = r.hovered();
    let ink = if b.leave {
        skin::LEAVE_TEXT
    } else if b.on {
        Color32::WHITE
    } else {
        TEXT
    };
    if b.leave {
        skin::bevel(
            &p,
            rect,
            0.45 * REM,
            if hot {
                pa_kit::HOVER_FILL.lerp_to_gamma(DANGER, 0.7)
            } else {
                DANGER
            },
            BORDER,
            DANGER_TOP,
            DANGER_BOTTOM,
        );
    } else if b.on {
        skin::control_on(&p, rect, 0.45 * REM);
    } else {
        skin::control(&p, rect, 0.45 * REM, if hot { skin::HOVER } else { RAISED });
    }
    let ico = Rect::from_min_size(
        Pos2::new(rect.center().x - 0.8 * REM, rect.top() + 10.2),
        vec2(1.6 * REM, 1.6 * REM),
    );
    let size = if b.glyph { GLYPH } else { 1.15 * REM };
    let (w, h) = skin::lay(ui, b.icon, size, size, ink, false).size();
    skin::ink(
        ui,
        ico.center() - vec2(w / 2.0, h / 2.0),
        b.icon,
        size,
        size,
        ink,
    );
    let lw = skin::text_w(ui, b.label, 0.72 * REM, false);
    skin::ink(
        ui,
        Pos2::new(rect.center().x - lw / 2.0, ico.bottom() + 3.2),
        b.label,
        0.72 * REM,
        0.72 * REM,
        ink,
    );
    if b.off {
        skin::veil(&p, rect, 0.45 * REM, SURFACE, 0.5);
    }
    if !b.tip.is_empty() {
        let tip = b.tip.to_owned();
        return r.on_hover_ui(move |ui| {
            house_label(ui, &tip, 17.0, TEXT);
        });
    }
    r
}

fn bar(
    ui: &mut Ui,
    geo: &BarGeo,
    state: &CallState,
    view: &mut CallView,
    theatre: bool,
    out: &mut Vec<Intent>,
) {
    let rect = geo.rect;
    let p = ui.painter().clone();
    if theatre {
        skin::panel_box(&p, rect, 0.6 * REM);
    } else {
        // `border-top:2px solid #0a0908; box-shadow: inset 0 1px 0 #2c2a28`.
        p.rect_filled(rect, 0.0, SURFACE);
        p.rect_filled(
            Rect::from_min_size(rect.min, vec2(rect.width(), BORDER_WIDTH)),
            0.0,
            BORDER,
        );
        p.rect_filled(
            Rect::from_min_size(rect.min + vec2(0.0, BORDER_WIDTH), vec2(rect.width(), 1.0)),
            0.0,
            skin::HAIRLINE,
        );
    }
    let mic = state.engine.mic_on;
    let cam = state.engine.cam_on;
    let sharing = state.engine.screen_on;
    let filter_lit = view.popover == Some(Popover::Filter) || state.filter != BgFilter::None;
    let mut buttons: Vec<BarButton<'_>> = vec![
        BarButton {
            key: "mic",
            icon: if mic { "🎙️" } else { "🔇" },
            glyph: false,
            label: "Mic",
            on: false,
            off: !mic,
            leave: false,
            tip: "Microphone",
        },
        BarButton {
            key: "cam",
            icon: if cam { "📷" } else { "🚫" },
            glyph: false,
            label: "Cam",
            on: false,
            off: !cam,
            leave: false,
            tip: "Camera",
        },
        BarButton {
            key: "screen",
            icon: "🖥️",
            glyph: false,
            label: if sharing { "Stop" } else { "Share" },
            on: sharing,
            off: false,
            leave: false,
            tip: "Share your screen",
        },
        BarButton {
            key: "react",
            icon: "😃",
            glyph: false,
            label: "React",
            on: view.popover == Some(Popover::React),
            off: false,
            leave: false,
            tip: "Send a reaction",
        },
        BarButton {
            key: "filter",
            icon: "🌫️",
            glyph: false,
            label: "Filter",
            on: filter_lit,
            off: false,
            leave: false,
            tip: "Background blur / virtual background",
        },
        BarButton {
            key: "chat",
            icon: "💬",
            glyph: false,
            label: "Chat",
            on: false,
            off: false,
            leave: false,
            tip: "Meeting chat",
        },
        BarButton {
            key: "people",
            icon: "👥",
            glyph: false,
            label: "People",
            on: false,
            off: false,
            leave: false,
            tip: "Participants",
        },
        BarButton {
            key: "devices",
            icon: "⚙️",
            glyph: false,
            label: "Devices",
            on: view.popover == Some(Popover::Devices),
            off: false,
            leave: false,
            tip: "Devices",
        },
    ];
    if !theatre {
        buttons.push(BarButton {
            key: "full",
            icon: "⛶",
            glyph: true,
            label: "Full",
            on: view.fullscreen,
            off: false,
            leave: false,
            tip: "Fullscreen",
        });
    }
    buttons.push(BarButton {
        key: "leave",
        icon: "🚪",
        glyph: false,
        label: "Leave",
        on: false,
        off: false,
        leave: true,
        tip: "Leave the meeting",
    });
    // The chat and people buttons carry no `on` of their own in the original: the tab inside the
    // panel does, and the bar button toggles the panel.
    let mut i = 0usize;
    for (pos, k) in &geo.rows {
        for j in 0..*k {
            let b = &buttons[i];
            i += 1;
            let r = Rect::from_min_size(
                Pos2::new(pos.x + j as f32 * (BTN_W + BTN_GAP), pos.y),
                vec2(BTN_W, BTN_H),
            );
            let resp = bar_button(ui, r, b);
            match b.key {
                "mic" if resp.clicked() => out.push(Intent::Mic(!mic)),
                "cam" if resp.clicked() => out.push(Intent::Camera(!cam)),
                "screen" if resp.clicked() => out.push(Intent::Screen(!sharing)),
                "react" => {
                    view.bar_anchors.insert("react", r);
                    if resp.clicked() {
                        view.toggle_pop(Popover::React);
                    }
                }
                "filter" => {
                    view.bar_anchors.insert("filter", r);
                    if resp.clicked() {
                        view.toggle_pop(Popover::Filter);
                    }
                }
                "devices" => {
                    view.bar_anchors.insert("devices", r);
                    if resp.clicked() {
                        view.toggle_pop(Popover::Devices);
                    }
                }
                "chat" if resp.clicked() => view.toggle_panel(Panel::Chat),
                "people" if resp.clicked() => view.toggle_panel(Panel::People),
                "full" if resp.clicked() => {
                    view.fullscreen = !view.fullscreen;
                    out.push(Intent::Fullscreen(view.fullscreen));
                }
                "leave" if resp.clicked() => out.push(Intent::LeaveCall),
                _ => {}
            }
        }
    }
    view.bar_rect = Some(rect);
}

/// Where a popover goes: centred over the bar and `POP_LIFT` above the bottom of the window (in
/// theatre, half a rem above the floating bar).
fn pop_pos(view: &CallView, size: Vec2, theatre: bool, screen: Rect) -> Pos2 {
    let bar = view.bar_rect.unwrap_or_else(|| {
        Rect::from_min_size(
            Pos2::new(screen.left(), screen.bottom() - BTN_H),
            vec2(screen.width(), BTN_H),
        )
    });
    let bottom = if theatre {
        bar.top() - 0.5 * REM
    } else {
        bar.bottom() - POP_LIFT
    };
    Pos2::new(bar.center().x - size.x / 2.0, bottom - size.y)
}

/// A device row's caption, as `.pa-conf-dev label` draws it: 0.72 rem, spaced, capitals.
const CAPTION: f32 = 0.72 * REM;

/// The popover's own frame: `padding:0.7rem` inside the 2 px border, children `0.5rem` apart.
const POP_PAD: f32 = 0.7 * REM + BORDER_WIDTH;
const POP_GAP: f32 = 0.5 * REM;

/// The rows of the Devices popover: `(icon, caption, devices, active id, which)`.
fn device_kinds(d: &pa_conference::DeviceReport) -> Vec<(&'static str, &'static str, usize)> {
    let mut v = Vec::new();
    for (icon, caption, n, which) in [
        ("📷", "📷 Camera", d.cameras.len(), 0usize),
        ("🎙", "🎙 Microphone", d.mics.len(), 1),
        ("🔊", "🔊 Speaker", d.speakers.len(), 2),
    ] {
        // Kinds with fewer than two devices have nothing to choose between.
        if n >= 2 {
            v.push((icon, caption, which));
        }
    }
    v
}

fn dev_label(icon: &str, dv: &pa_conference::DeviceInfo, i: usize) -> String {
    if dv.label.is_empty() {
        format!("{icon} {}", i + 1)
    } else {
        dv.label.clone()
    }
}

/// The Devices popover: a caption and a `<select>` on each row, 46 px tall.
fn devices_pop(
    ctx: &Context,
    state: &CallState,
    view: &mut CallView,
    theatre: bool,
    out: &mut Vec<Intent>,
) -> Rect {
    let screen = ctx.content_rect();
    let rows = device_kinds(&state.devices);
    let measure = |s: &str, size: f32, bold: bool| -> f32 {
        let l = pa_kit::TextHost::of(ctx).layout(
            ctx,
            &pa_kit::RichText::plain(s),
            size,
            size,
            TEXT,
            None,
            pa_text::Align::Start,
        );
        let _ = bold;
        l.size().0
    };
    let select_w = |texts: &[String]| -> f32 {
        texts
            .iter()
            .map(|t| measure(t, 0.9 * REM, false))
            .fold(0.0, f32::max)
            + 2.0 * 0.4 * REM
            + 2.0 * BORDER_WIDTH
            + 24.0
    };
    // Row widths: the caption, then the select as wide as its widest option.
    let mut spec = Vec::new();
    for (icon, caption, which) in &rows {
        let list = match which {
            0 => &state.devices.cameras,
            1 => &state.devices.mics,
            _ => &state.devices.speakers,
        };
        let names: Vec<String> = list
            .iter()
            .enumerate()
            .map(|(i, d)| dev_label(icon, d, i))
            .collect();
        let cap = caption.to_uppercase();
        let cap_w: f32 = cap
            .chars()
            .map(|c| measure(&c.to_string(), CAPTION, false) + 1.0)
            .sum();
        spec.push((*caption, cap, cap_w, select_w(&names), names, *which));
    }
    let none_w = measure("No selectable devices.", 1.0 * REM, false);
    let content_w = if spec.is_empty() {
        none_w
    } else {
        spec.iter().map(|s| s.2 + s.3).fold(0.0, f32::max)
    }
    .max(16.0 * REM - 2.0 * POP_PAD);
    let row_h = 40.0;
    let content_h = if spec.is_empty() {
        1.4 * REM
    } else {
        spec.len() as f32 * row_h + (spec.len() as f32 - 1.0) * POP_GAP
    };
    let size = vec2(content_w + 2.0 * POP_PAD, content_h + 2.0 * POP_PAD);
    let pos = pop_pos(view, size, theatre, screen);
    let rect = Rect::from_min_size(pos, size);
    egui::Area::new(Id::unique("pa-call/pop/dev"))
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            ui.set_clip_rect(rect.expand(30.0));
            skin::panel_box(ui.painter(), rect, 0.6 * REM);
            ui.allocate_rect(rect, Sense::hover());
            let mut y = rect.top() + POP_PAD;
            let x = rect.left() + POP_PAD;
            if spec.is_empty() {
                skin::text(
                    ui,
                    Pos2::new(x, y),
                    "No selectable devices.",
                    REM,
                    1.4 * REM,
                    MUTED,
                    false,
                );
            }
            for (caption, cap, cap_w, sel_w, names, which) in &spec {
                let list = match which {
                    0 => &state.devices.cameras,
                    1 => &state.devices.mics,
                    _ => &state.devices.speakers,
                };
                let active = match which {
                    0 => &state.devices.cam_id,
                    1 => &state.devices.mic_id,
                    _ => &state.devices.speaker_id,
                };
                skin::text_spaced(
                    ui,
                    Pos2::new(x, y + (row_h - CAPTION) / 2.0),
                    cap,
                    caption,
                    CAPTION,
                    DIM,
                    1.0,
                );
                let sel = list
                    .iter()
                    .position(|dv| Some(&dv.id) == active.as_ref())
                    .unwrap_or(0);
                let mut pick = sel;
                let at = Rect::from_min_size(Pos2::new(x + cap_w, y), vec2(*sel_w, row_h));
                put(ui, at, |ui| {
                    let look = pa_kit::SelectLook {
                        height: row_h,
                        pad_x: 0.4 * REM,
                        radius: 0.35 * REM,
                        bottom_bevel: true,
                        font: 0.9 * REM,
                        chevron: true,
                    };
                    let r = pa_kit::select(
                        ui,
                        ("pa-call/dev", *which),
                        &names[sel],
                        *sel_w,
                        look,
                        |ui| {
                            for (i, n) in names.iter().enumerate() {
                                if pa_kit::select_item(ui, i == sel, n) {
                                    pick = i;
                                }
                            }
                        },
                    );
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::ComboBox, true, *caption)
                    });
                });
                if pick != sel {
                    let id = list[pick].id.clone();
                    out.push(match which {
                        0 => Intent::SwitchCamera(id),
                        1 => Intent::SwitchMic(id),
                        _ => Intent::SwitchSpeaker(id),
                    });
                }
                y += row_h + POP_GAP;
            }
        });
    rect
}

/// The Reaction popover: a caption over five 3.3 rem squares.
fn react_pop(
    ctx: &Context,
    view: &mut CallView,
    theatre: bool,
    out: &mut Vec<Intent>,
    close: &mut bool,
) -> Rect {
    let screen = ctx.content_rect();
    let side = 3.3 * REM;
    let n = pa_conference::REACTIONS.len() as f32;
    let content_w = n * side + (n - 1.0) * 0.4 * REM;
    let title_h = 15.0;
    let size = vec2(
        content_w + 2.0 * POP_PAD,
        2.0 * POP_PAD + title_h + POP_GAP + side,
    );
    let pos = pop_pos(view, size, theatre, screen);
    let rect = Rect::from_min_size(pos, size);
    egui::Area::new(Id::unique("pa-call/pop/react"))
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            skin::panel_box(ui.painter(), rect, 0.6 * REM);
            ui.allocate_rect(rect, Sense::hover());
            let x = rect.left() + POP_PAD;
            let y = rect.top() + POP_PAD;
            skin::text_spaced(
                ui,
                Pos2::new(x, y),
                "REACTION",
                "Reaction",
                CAPTION,
                DIM,
                1.0,
            );
            for (i, id) in pa_conference::REACTIONS.iter().enumerate() {
                let r = Rect::from_min_size(
                    Pos2::new(x + i as f32 * (side + 0.4 * REM), y + title_h + POP_GAP),
                    vec2(side, side),
                );
                let resp = skin::hit(ui, r, ("react", *id), reaction_label(id), true);
                let shown = if resp.hovered() {
                    r.translate(vec2(0.0, -2.0))
                } else {
                    r
                };
                skin::control(
                    ui.painter(),
                    shown,
                    0.45 * REM,
                    if resp.hovered() {
                        skin::CARD_HOVER
                    } else {
                        INSET
                    },
                );
                skin::text_centered_ink(
                    ui,
                    shown,
                    reaction_emoji(id).unwrap_or(""),
                    1.85 * REM,
                    TEXT,
                );
                if resp.clicked() {
                    out.push(Intent::React((*id).to_owned()));
                    *close = true; // one tap, one reaction
                }
            }
        });
    rect
}

/// The Camera background popover: a 4 column grid of cards, a wide button and the picker's note.
fn filter_pop(
    ctx: &Context,
    state: &CallState,
    view: &mut CallView,
    theatre: bool,
    out: &mut Vec<Intent>,
    close: &mut bool,
) -> Rect {
    let screen = ctx.content_rect();
    let (card_w, card_h, gap) = (5.4 * REM, 5.0 * REM, 0.4 * REM);
    let content_w = 4.0 * card_w + 3.0 * gap;
    let rows = BgFilter::ALL.len().div_ceil(4) as f32;
    let grid_h = rows * card_h + (rows - 1.0) * gap;
    let title_h = 15.0;
    let wide_h = 42.0;
    let note = view
        .filters_unavailable
        .clone()
        .or_else(|| view.filter_note.clone());
    let note_h = match &note {
        Some(n) => {
            let l = pa_kit::TextHost::of(ctx).layout(
                ctx,
                &pa_kit::RichText::plain(n.as_str()),
                0.78 * REM,
                0.78 * REM * 1.35,
                MUTED,
                Some(20.0 * REM),
                pa_text::Align::Start,
            );
            l.size().1
        }
        None => 0.0,
    };
    let size = vec2(
        content_w + 2.0 * POP_PAD,
        2.0 * POP_PAD + title_h + grid_h + wide_h + note_h + 4.0 * POP_GAP,
    );
    let pos = pop_pos(view, size, theatre, screen);
    let rect = Rect::from_min_size(pos, size);
    let unavailable = view.filters_unavailable.is_some();
    let custom_stored = view.custom_stored;
    egui::Area::new(Id::unique("pa-call/pop/filter"))
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            skin::panel_box(ui.painter(), rect, 0.6 * REM);
            ui.allocate_rect(rect, Sense::hover());
            let x = rect.left() + POP_PAD;
            let mut y = rect.top() + POP_PAD;
            skin::text_spaced(
                ui,
                Pos2::new(x, y),
                "CAMERA BACKGROUND",
                "Camera background",
                CAPTION,
                DIM,
                1.0,
            );
            y += title_h + POP_GAP;
            for (i, f) in BgFilter::ALL.into_iter().enumerate() {
                let caption = if f == BgFilter::Custom && !custom_stored {
                    "Pick…"
                } else {
                    f.label()
                };
                let enabled = !unavailable || f == BgFilter::None;
                let r = Rect::from_min_size(
                    Pos2::new(
                        x + (i % 4) as f32 * (card_w + gap),
                        y + (i / 4) as f32 * (card_h + gap),
                    ),
                    vec2(card_w, card_h),
                );
                let resp = skin::hit(ui, r, ("filter", i), caption, enabled);
                let on = state.filter == f;
                let p = ui.painter().clone();
                if on {
                    skin::control_on(&p, r, 0.45 * REM);
                } else {
                    skin::control(
                        &p,
                        r,
                        0.45 * REM,
                        if resp.hovered() && enabled {
                            skin::CARD_HOVER
                        } else {
                            INSET
                        },
                    );
                }
                // `padding:0.25rem` inside the border; the preview and the caption are centred as
                // one block.
                let inner = r.shrink(BORDER_WIDTH + 0.25 * REM);
                let (prev_h, cap_h, g) = (2.4 * REM, 14.0, 0.25 * REM);
                let top = inner.center().y - (prev_h + g + cap_h) / 2.0;
                let prev =
                    Rect::from_min_size(Pos2::new(inner.left(), top), vec2(inner.width(), prev_h));
                crate::previews::paint(ui, prev, f, custom_stored);
                let ink = if on { Color32::WHITE } else { TEXT };
                let cw = skin::text_w(ui, caption, 0.7 * REM, false);
                let cap_r = Rect::from_min_size(
                    Pos2::new(
                        inner.center().x - cw.min(inner.width()) / 2.0,
                        prev.bottom() + g,
                    ),
                    vec2(cw.min(inner.width()), cap_h),
                );
                skin::ink_clipped(ui, cap_r, caption, 0.7 * REM, cap_h, ink);
                if !enabled {
                    skin::veil(&p, r, 0.45 * REM, SURFACE, 0.45);
                }
                if enabled && resp.clicked() {
                    if f == BgFilter::Custom && !custom_stored {
                        out.push(Intent::PickBackground);
                    } else {
                        out.push(Intent::Filter(f));
                        *close = true;
                    }
                }
            }
            y += grid_h + POP_GAP;
            let w = Rect::from_min_size(Pos2::new(x, y), vec2(content_w, wide_h));
            let resp = skin::hit(ui, w, "pick", "🖼️ Choose an image…", true);
            skin::control(
                ui.painter(),
                w,
                0.4 * REM,
                if resp.hovered() { skin::HOVER } else { INSET },
            );
            skin::text_centered_ink(ui, w, "🖼️ Choose an image…", 0.85 * REM, TEXT);
            if resp.clicked() {
                out.push(Intent::PickBackground);
            }
            y += wide_h + POP_GAP;
            if let Some(n) = &note {
                put(
                    ui,
                    Rect::from_min_size(Pos2::new(x, y), vec2(20.0 * REM, note_h)),
                    |ui| {
                        let o = pa_kit::UserTextOpts {
                            size: 0.78 * REM,
                            line_height: 0.78 * REM * 1.35,
                            color: skin::ERROR,
                            wrap: true,
                            selectable: false,
                            ..pa_kit::UserTextOpts::default()
                        };
                        let mut sink: Vec<KitIntent> = Vec::new();
                        user_text_ext(ui, &RichText::plain(n.as_str()), &o, &mut sink);
                    },
                );
            }
        });
    rect
}

fn popovers(
    ctx: &Context,
    state: &CallState,
    view: &mut CallView,
    theatre: bool,
    out: &mut Vec<Intent>,
) {
    let Some(p) = view.popover else { return };
    let mut close = false;
    let rect = match p {
        Popover::React => react_pop(ctx, view, theatre, out, &mut close),
        Popover::Devices => devices_pop(ctx, state, view, theatre, out),
        Popover::Filter => filter_pop(ctx, state, view, theatre, out, &mut close),
    };
    // A press outside the popover and off the three buttons that open one closes it.
    let on_button = |pos: Pos2| view.bar_anchors.values().any(|r| r.contains(pos));
    let dismissed = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|pos| !rect.contains(pos) && !on_button(pos))
    });
    if dismissed || close {
        view.popover = None;
    }
}

/// One line of the chat log, as `.ln` sets it: `0.92 rem` with a `1.35` line, the time dim, the
/// sender bold in the link blue.
fn chat_line(ui: &mut Ui, l: &crate::state::ChatLine, idx: usize) {
    let mut rt = RichText::plain(format!("{} ", hhmm_local(l.at_ms)));
    rt.spans[0].style.color = Some([0x81, 0x85, 0x86, 0xff]);
    rt.push(
        format!("{}:", l.from),
        SpanStyle {
            bold: true,
            color: Some([0x49, 0x98, 0xc0, 0xff]),
            ..SpanStyle::default()
        },
    );
    rt.push(format!(" {}", l.text), SpanStyle::default());
    ui.push_id(idx, |ui| {
        let mut sink: Vec<KitIntent> = Vec::new();
        let o = pa_kit::UserTextOpts {
            size: 0.92 * REM,
            line_height: 0.92 * REM * 1.35,
            ..pa_kit::UserTextOpts::default()
        };
        user_text_ext(ui, &rt, &o, &mut sink);
    });
}

/// The chat input, `.pa-conf-chatin`: no side or bottom border, a 2 px one on top, the surface
/// colour, 1 rem type and `0.55rem 0.6rem` padding, 51 px tall in all.
const CHAT_IN_H: f32 = 2.2 * REM;

fn chat_panel(
    ui: &mut Ui,
    rect: Rect,
    state: &CallState,
    view: &mut CallView,
    out: &mut Vec<Intent>,
) {
    let log_rect = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.bottom() - CHAT_IN_H));
    put(ui, log_rect.shrink2(vec2(0.6 * REM, 0.5 * REM)), |ui| {
        ui.spacing_mut().item_spacing.y = 0.25 * REM;
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let start = state.chat.len().saturating_sub(CHAT_LOG_CAP);
                for (i, l) in state.chat.iter().enumerate().skip(start) {
                    chat_line(ui, l, i);
                }
            });
    });
    let in_rect = Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - CHAT_IN_H), rect.max);
    let id = Id::unique("pa-call/chat-input");
    let focused = ui.memory(|m| m.has_focus(id));
    let p = ui.painter().clone();
    p.rect_filled(in_rect, 0.0, INSET);
    p.rect_filled(
        Rect::from_min_size(in_rect.min, vec2(in_rect.width(), BORDER_WIDTH)),
        0.0,
        BORDER,
    );
    p.rect_filled(
        Rect::from_min_size(
            in_rect.min + vec2(0.0, BORDER_WIDTH),
            vec2(in_rect.width(), 2.0),
        ),
        0.0,
        BEVEL_TOP,
    );
    if focused {
        // The ring the browser draws round a focused field.
        p.rect_stroke(
            in_rect,
            0.0,
            egui::Stroke::new(1.0, Color32::WHITE),
            egui::StrokeKind::Outside,
        );
    }
    let text_w = in_rect.width() - 2.0 * 0.6 * REM;
    let font = egui::FontId::new(REM, egui::FontFamily::Proportional);
    let row_h = ui.fonts_mut(|f| f.row_height(&font));
    let line = REM;
    let at = Rect::from_min_size(
        Pos2::new(
            in_rect.left() + 0.6 * REM,
            in_rect.top() + BORDER_WIDTH + 0.55 * REM + (line - row_h) / 2.0,
        ),
        vec2(text_w, row_h),
    );
    put(ui, at, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let edit = egui::TextEdit::singleline(&mut view.draft)
            .id(id)
            .frame(egui::Frame::NONE)
            .desired_width(text_w)
            .font(font)
            .text_color(TEXT)
            .char_limit(CHAT_INPUT_MAX)
            // `::placeholder` is Chromium's own grey, not a skin token.
            .hint_text(egui::RichText::new("Message the meeting…").color(Color32::from_rgb(0x75, 0x75, 0x75)));
        let resp = edit.show(ui).response;
        ui.ctx()
            .accesskit_node_builder(id, |n| n.set_label("Message the meeting"));
        if std::mem::take(&mut view.focus_chat) {
            ui.memory_mut(|m| m.request_focus(id));
        }
        // Enter sends the trimmed text if non-empty and clears the input in every case.
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let text = pa_shared::js::trim(&view.draft).to_owned();
            if !text.is_empty() {
                out.push(Intent::Chat(crate::cap_chat(&text).to_owned()));
            }
            view.draft.clear();
            ui.memory_mut(|m| m.request_focus(id));
        }
    });
}

/// A People row: `padding:0.4rem 0.5rem`, a hairline under it, the name growing, the mic and
/// camera icons, then `Mute for all`, and a second line with the volume controls.
const ROW_PAD_Y: f32 = 0.4 * REM;
const ROW_PAD_X: f32 = 0.5 * REM;
const ROW_GAP: f32 = 0.5 * REM;
const NAME_H: f32 = 19.0;
const MUTE_ALL_H: f32 = 28.0;
/// A local row's line is as tall as its icons.
const ICON_LINE: f32 = 23.0;
const VOL_H: f32 = 32.0;

fn people_panel(
    ui: &mut Ui,
    rect: Rect,
    state: &CallState,
    view: &mut CallView,
    out: &mut Vec<Intent>,
) {
    put(ui, rect.shrink2(vec2(0.2 * REM, 0.4 * REM)), |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                // The local row first, then the remotes in the order the engine gave (never reordered).
                let ordered = state
                    .participants
                    .iter()
                    .filter(|p| p.is_local)
                    .chain(state.participants.iter().filter(|p| !p.is_local));
                for p in ordered {
                    let row_h = if p.is_local {
                        ROW_PAD_Y * 2.0 + ICON_LINE + 1.0
                    } else {
                        ROW_PAD_Y * 2.0 + MUTE_ALL_H + ROW_GAP + VOL_H + 1.0
                    };
                    let (row, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
                    ui.push_id(&p.identity, |ui| people_row(ui, row, p, view, out));
                }
            });
    });
}

fn people_row(
    ui: &mut Ui,
    row: Rect,
    p: &pa_conference::Participant,
    view: &mut CallView,
    out: &mut Vec<Intent>,
) {
    ui.painter().rect_filled(
        Rect::from_min_max(Pos2::new(row.left(), row.bottom() - 1.0), row.max),
        0.0,
        skin::HAIRLINE,
    );
    let inner = Rect::from_min_max(
        Pos2::new(row.left() + ROW_PAD_X, row.top() + ROW_PAD_Y),
        Pos2::new(row.right() - ROW_PAD_X, row.bottom() - 1.0 - ROW_PAD_Y),
    );
    let line1 = if p.is_local { ICON_LINE } else { MUTE_ALL_H };
    // The original's colour emoji are wider than the bundled font's, which makes the pair 80.6 px
    // across with a gap between; the two glyphs keep that span.
    let icons_w = 4.03 * REM;
    let mut right = inner.right();
    // `Mute for all`: 0.8 rem, `padding:0.2rem 0.4rem`.
    if !p.is_local {
        let label = "Mute for all";
        let w = skin::text_w(ui, label, 0.8 * REM, false) + 2.0 * 0.4 * REM + 2.0 * BORDER_WIDTH;
        let r = Rect::from_min_size(
            Pos2::new(inner.right() - w, inner.top()),
            vec2(w, MUTE_ALL_H),
        );
        let enabled = !p.mic_muted;
        let resp = skin::hit(ui, r, "muteall", label, enabled);
        skin::control(
            ui.painter(),
            r,
            0.35 * REM,
            if resp.hovered() && enabled {
                skin::HOVER
            } else {
                INSET
            },
        );
        skin::ink(
            ui,
            Pos2::new(
                r.left() + BORDER_WIDTH + 0.4 * REM,
                r.center().y - 0.4 * REM,
            ),
            label,
            0.8 * REM,
            0.8 * REM,
            TEXT,
        );
        if !enabled {
            skin::veil(ui.painter(), r, 0.35 * REM, SURFACE, 0.4);
        }
        if resp
            .on_hover_ui(|ui| {
                house_label(
                    ui,
                    "Turn their microphone off for everyone (they can unmute themselves)",
                    17.0,
                    TEXT,
                );
            })
            .clicked()
        {
            out.push(Intent::RequestMute(p.identity.clone()));
        }
        right = r.left() - ROW_GAP;
    }
    let icons_x = right - icons_w;
    let top = inner.top() + (line1 - ICON_LINE) / 2.0;
    let (mic, cam) = (
        if p.mic_muted { "🔇" } else { "🎙" },
        if p.camera { "📷" } else { "🚫" },
    );
    let cam_w = skin::text_w(ui, cam, 0.95 * REM, false);
    skin::text(
        ui,
        Pos2::new(icons_x, top),
        mic,
        0.95 * REM,
        ICON_LINE,
        TEXT,
        false,
    );
    skin::text(
        ui,
        Pos2::new(icons_x + icons_w - cam_w, top),
        cam,
        0.95 * REM,
        ICON_LINE,
        TEXT,
        false,
    );
    // The name takes what is left of the line; a long one is cut rather than wrapped.
    let name_w = (icons_x - ROW_GAP - inner.left()).max(10.0);
    let name_rect = Rect::from_min_size(inner.min, vec2(name_w, line1));
    put(ui, name_rect, |ui| {
        ui.set_clip_rect(name_rect);
        let mut sink: Vec<KitIntent> = Vec::new();
        let o = pa_kit::UserTextOpts {
            size: 0.95 * REM,
            line_height: NAME_H,
            wrap: false,
            selectable: false,
            ..pa_kit::UserTextOpts::default()
        };
        let who = if p.is_local { "You" } else { p.name.as_str() };
        ui.add_space((line1 - NAME_H) / 2.0);
        user_text_ext(ui, &RichText::plain(who), &o, &mut sink);
    });
    if p.is_local {
        return;
    }
    let y = inner.top() + MUTE_ALL_H + ROW_GAP;
    // The mute-for-me button: 0.85 rem emoji, 41 px wide.
    let (g, tip) = if p.muted_locally {
        ("🔇", "Unmute for me")
    } else {
        ("🔊", "Mute for me")
    };
    let mb = Rect::from_min_size(Pos2::new(inner.left(), y), vec2(41.0, VOL_H));
    let resp = skin::hit(ui, mb, "mutelocal", g, true);
    skin::bevel(
        ui.painter(),
        mb,
        0.35 * REM,
        if resp.hovered() { skin::HOVER } else { INSET },
        if p.muted_locally { DANGER } else { BORDER },
        BEVEL_TOP,
        BEVEL_BOTTOM,
    );
    skin::text_centered_ink(
        ui,
        mb,
        g,
        0.85 * REM,
        if p.muted_locally { skin::ERROR } else { TEXT },
    );
    if resp.on_hover_text(tip).clicked() {
        out.push(Intent::MuteLocal {
            identity: p.identity.clone(),
            muted: !p.muted_locally,
        });
    }
    let pct_w = 2.6 * REM;
    let slider_x = mb.right() + ROW_GAP;
    let slider_w = (inner.right() - pct_w - ROW_GAP - slider_x).max(40.0);
    let stored = (p.volume * 100.0).round();
    // A slider that has focus or the pointer is not overwritten by an incoming participant update.
    let mut v = *view.vol_edit.get(&p.identity).unwrap_or(&stored);
    let sr = Rect::from_min_size(
        Pos2::new(slider_x, y + (VOL_H - 20.0) / 2.0),
        vec2(slider_w, 20.0),
    );
    let who = p.name.clone();
    let r = put_ret(ui, sr, |ui| {
        pa_kit::slider(
            ui,
            &format!("Volume of {who}"),
            &mut v,
            0.0..=100.0,
            1.0,
            slider_w,
        )
    });
    if r.changed() {
        out.push(Intent::Volume {
            identity: p.identity.clone(),
            volume: v / 100.0,
        });
    }
    if r.dragged() || r.has_focus() {
        view.vol_edit.insert(p.identity.clone(), v);
    } else {
        view.vol_edit.remove(&p.identity);
    }
    let pct = format!("{}%", v.round() as i32);
    let pw = skin::text_w(ui, &pct, 0.8 * REM, false);
    skin::text(
        ui,
        Pos2::new(inner.right() - pw, y + (VOL_H - 0.8 * REM) / 2.0),
        &pct,
        0.8 * REM,
        0.8 * REM,
        MUTED,
        false,
    );
}

/// [`put`] that hands back what the closure returns.
fn put_ret<R>(ui: &mut Ui, rect: Rect, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), f)
        .inner
}

/// `.pa-conf-side`: a 2 px left border, the tab row on the deep inset, then the open panel.
fn side_panel(
    ui: &mut Ui,
    rect: Rect,
    state: &CallState,
    view: &mut CallView,
    out: &mut Vec<Intent>,
) {
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.0, SURFACE);
    p.rect_filled(
        Rect::from_min_size(rect.min, vec2(BORDER_WIDTH, rect.height())),
        0.0,
        BORDER,
    );
    let body = Rect::from_min_max(Pos2::new(rect.left() + BORDER_WIDTH, rect.top()), rect.max);
    // `.pa-conf-tabs`: `padding:0.35rem; gap:0.35rem`, `border-bottom:2px`.
    let pad = 0.35 * REM;
    let tabs_h = 2.0 * pad + 2.5 * REM + BORDER_WIDTH;
    let tabs = Rect::from_min_size(body.min, vec2(body.width(), tabs_h));
    p.rect_filled(tabs, 0.0, DEEP_INSET);
    p.rect_filled(
        Rect::from_min_max(
            Pos2::new(tabs.left(), tabs.bottom() - BORDER_WIDTH),
            tabs.max,
        ),
        0.0,
        BORDER,
    );
    let tab_w = (body.width() - 2.0 * pad - pad) / 2.0;
    for (i, (panel, icon, label)) in [(Panel::Chat, "💬", "Chat"), (Panel::People, "👥", "People")]
        .into_iter()
        .enumerate()
    {
        let r = Rect::from_min_size(
            Pos2::new(
                body.left() + pad + i as f32 * (tab_w + pad),
                body.top() + pad,
            ),
            vec2(tab_w, 2.5 * REM),
        );
        let on = view.panel == Some(panel);
        let resp = skin::hit(ui, r, ("tab", label), label, true);
        let pp = ui.painter().clone();
        if on {
            pp.rect_filled(r, 0.35 * REM, SEGMENT_ON);
            let inset = (0.35 * REM) * 0.55;
            pp.rect_filled(
                Rect::from_min_max(
                    Pos2::new(r.left() + inset, r.top()),
                    Pos2::new(r.right() - inset, r.top() + 2.0),
                ),
                0.0,
                Color32::from_white_alpha(36),
            );
            pp.rect_filled(
                Rect::from_min_max(
                    Pos2::new(r.left() + inset, r.bottom() - 2.0),
                    Pos2::new(r.right() - inset, r.bottom()),
                ),
                0.0,
                Color32::from_black_alpha(89),
            );
        } else if resp.hovered() {
            pp.rect_filled(r, 0.35 * REM, Color32::from_white_alpha(6));
        }
        let ink = if on { Color32::WHITE } else { MUTED };
        let lw = skin::text_w(ui, label, 0.95 * REM, false);
        let total = 1.6 * REM + 0.3 * REM + lw;
        let x0 = r.center().x - total / 2.0;
        let ico = Rect::from_min_size(
            Pos2::new(x0, r.top() + (r.height() - 1.6 * REM) / 2.0),
            vec2(1.6 * REM, 1.6 * REM),
        );
        let (w, h) = skin::lay(ui, icon, 1.15 * REM, 1.15 * REM, ink, false).size();
        skin::ink(
            ui,
            ico.center() - vec2(w / 2.0, h / 2.0),
            icon,
            1.15 * REM,
            1.15 * REM,
            ink,
        );
        skin::ink(
            ui,
            Pos2::new(ico.right() + 0.3 * REM, r.center().y - 0.95 * REM / 2.0),
            label,
            0.95 * REM,
            0.95 * REM,
            ink,
        );
        if resp.clicked() {
            view.toggle_panel(panel);
        }
    }
    let content = Rect::from_min_max(Pos2::new(body.left(), tabs.bottom()), body.max);
    match view.panel {
        Some(Panel::Chat) => chat_panel(ui, content, state, view, out),
        Some(Panel::People) => people_panel(ui, content, state, view, out),
        None => {}
    }
}

fn stage(
    ui: &mut Ui,
    rect: Rect,
    state: &CallState,
    view: &mut CallView,
    tex: TexLookup<'_>,
    now_s: f64,
    out: &mut Vec<Intent>,
) {
    ui.painter().rect_filled(rect, 0.0, DEEP_INSET);
    let theatre = view.layout == Layout::Theatre;
    let focus_key = view.focus.clone().filter(|_| view.layout != Layout::Grid);
    let focused = focus_key
        .as_ref()
        .and_then(|k| state.tiles.iter().find(|t| &t.key == k));
    if state.tiles.is_empty() {
        put(ui, rect.shrink(GRID_PAD), |ui| {
            ui.centered_and_justified(|ui| {
                house_label(ui, "Waiting for people…", 19.0, DIM);
            });
        });
        return;
    }
    match focused {
        None => {
            let n = state.tiles.len();
            for (i, t) in state.tiles.iter().enumerate() {
                let (x, y, w, h) = grid_cell(i, n, rect.width(), rect.height());
                let r = Rect::from_min_size(rect.min + vec2(x, y), vec2(w, h)).intersect(rect);
                if r.width() < 2.0 || r.height() < 2.0 {
                    continue;
                }
                let resp = draw_tile(ui, r, state, t, tex, true);
                if resp.clicked() {
                    view.focus = Some(t.key.clone());
                    view.layout = Layout::Focus;
                    view.focus_click_s = now_s;
                }
            }
        }
        Some(ft) => {
            let strip_tiles: Vec<_> = state.tiles.iter().filter(|t| t.key != ft.key).collect();
            let show_strip = !theatre && !view.strip_collapsed && !strip_tiles.is_empty();
            let strip_h = if show_strip { STRIP_H } else { 0.0 };
            let main =
                Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.bottom() - strip_h))
                    .shrink(if theatre { 0.0 } else { GRID_PAD });
            let look = TileLook {
                label: true,
                flat: theatre,
                contain: true,
            };
            let resp = draw_tile_look(ui, main, state, ft, tex, look);
            // Double-click pops a level unless it comes right after the focusing click.
            if resp.double_clicked() && now_s - view.focus_click_s >= DBLCLICK_GUARD_S {
                view.escape(out);
            }
            if !theatre {
                focus_controls(ui, main, view, out);
            }
            if show_strip {
                let th = strip_h - 2.0 * GRID_PAD;
                let tw = th * 16.0 / 9.0;
                let k = strip_tiles.len() as f32;
                let row_w = k * tw + (k - 1.0) * GRID_GAP;
                let mut x = rect.left() + ((rect.width() - row_w) / 2.0).max(GRID_PAD);
                for t in strip_tiles {
                    let r = Rect::from_min_size(
                        Pos2::new(x, rect.bottom() - strip_h + GRID_PAD),
                        vec2(tw, th),
                    );
                    if r.right() > rect.right() {
                        break;
                    }
                    if draw_tile(ui, r, state, t, tex, true).clicked() {
                        view.focus = Some(t.key.clone());
                        view.focus_click_s = now_s;
                    }
                    x += tw + GRID_GAP;
                }
            }
        }
    }
}

/// `.pa-conf-spot-ctl`: three 2.4 rem squares in the focused tile's top right corner, 0.55 rem in,
/// 0.35 rem apart.
fn focus_controls(ui: &mut Ui, main: Rect, view: &mut CallView, out: &mut Vec<Intent>) {
    let side = 2.4 * REM;
    let controls: [(&str, bool, &str, bool); 3] = [
        ("▦", true, "Back to the grid (Esc)", false),
        (
            "👥",
            false,
            "Show / hide participants",
            view.strip_collapsed,
        ),
        (
            "⛶",
            true,
            "Fullscreen — just the picture (Esc to come back)",
            false,
        ),
    ];
    let right = main.right() + GRID_PAD - 0.55 * REM;
    let top = main.top() - GRID_PAD + 0.55 * REM;
    for (i, (icon, glyph, tip, on)) in controls.into_iter().enumerate() {
        let x = right - (3 - i) as f32 * side - (2 - i) as f32 * 0.35 * REM;
        let r = Rect::from_min_size(Pos2::new(x, top), vec2(side, side));
        let resp = skin::hit(ui, r, ("spot", i), tip, true);
        if on {
            skin::control_on(ui.painter(), r, 0.35 * REM);
        } else {
            skin::control(
                ui.painter(),
                r,
                0.35 * REM,
                if resp.hovered() { skin::HOVER } else { INSET },
            );
        }
        let size = if glyph {
            if icon == "▦" { 1.15 * REM } else { GLYPH }
        } else {
            1.15 * REM
        };
        skin::text_centered_ink(ui, r, icon, size, if on { Color32::WHITE } else { TEXT });
        let resp = resp.on_hover_ui(|ui| {
            house_label(ui, tip, 17.0, TEXT);
        });
        if resp.clicked() {
            match i {
                0 => {
                    view.layout = Layout::Grid;
                    view.focus = None;
                }
                1 => view.strip_collapsed = !view.strip_collapsed,
                _ => view.set_layout(Layout::Theatre, out),
            }
        }
    }
}

fn effects(ui: &mut Ui, rect: Rect, state: &CallState) {
    let now = state.now_ms;
    for p in &state.fx.particles {
        let age = now.saturating_sub(p.born_ms);
        if age < p.delay_ms {
            continue;
        }
        let t = ((age - p.delay_ms) as f32 / p.dur_ms as f32).clamp(0.0, 1.0);
        let x = rect.left() + rect.width() * p.left_pct / 100.0 + p.drift_px * t;
        let y = rect.bottom() - (rect.height() * 0.9) * t;
        let a = if t > 0.7 { 1.0 - (t - 0.7) / 0.3 } else { 1.0 };
        let size = p.size_rem * REM;
        put(
            ui,
            Rect::from_min_size(Pos2::new(x, y), vec2(size * 1.5, size * 1.5)),
            |ui| {
                let c = Color32::from_white_alpha((a * 255.0) as u8);
                house_label(ui, p.emoji, size, c);
            },
        );
    }
    if let Some(h) = &state.fx.hero
        && now.saturating_sub(h.born_ms) < HERO_MS
    {
        let c = Pos2::new(rect.center().x, rect.top() + rect.height() * 0.44);
        put(
            ui,
            Rect::from_center_size(c, vec2(rect.width(), 120.0)),
            |ui| {
                ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                    house_label(ui, h.emoji, 64.0, TEXT);
                    let mut sink: Vec<KitIntent> = Vec::new();
                    let o = pa_kit::UserTextOpts {
                        selectable: false,
                        wrap: false,
                        ..pa_kit::UserTextOpts::default()
                    };
                    user_text_ext(ui, &RichText::plain(h.name.clone()), &o, &mut sink);
                });
            },
        );
    }
}

/// `.pa-conf-toast`: a panel 3.4 rem from the top (0.8 rem in theatre), `padding:0.5rem 0.8rem`,
/// 0.95 rem type, fading over its last half second.
fn toast(ui: &mut Ui, screen: Rect, theatre: bool, state: &CallState) {
    let Some(t) = &state.toast else { return };
    let Some(a) = t.opacity(state.now_ms) else {
        return;
    };
    let size = 0.95 * REM;
    let line = 1.3 * REM;
    let max_w = screen.width() * 0.8;
    let host = pa_kit::TextHost::of(ui.ctx());
    let l = host.layout(
        ui.ctx(),
        &RichText::plain(t.text.as_str()),
        size,
        line,
        Color32::from_white_alpha((255.0 * a) as u8).gamma_multiply(1.0),
        Some(max_w - 2.0 * 0.8 * REM - 2.0 * BORDER_WIDTH),
        pa_text::Align::Center,
    );
    let (tw, th) = l.size();
    let w = tw.ceil() + 2.0 * 0.8 * REM + 2.0 * BORDER_WIDTH;
    let h = th.ceil() + 2.0 * 0.5 * REM + 2.0 * BORDER_WIDTH;
    let top = if theatre { 0.8 * REM } else { 3.4 * REM };
    let r = Rect::from_min_size(
        Pos2::new(screen.center().x - w / 2.0, screen.top() + top),
        vec2(w, h),
    );
    if a >= 0.99 {
        skin::panel_box(ui.painter(), r, 0.6 * REM);
    } else {
        skin::bevel(
            ui.painter(),
            r,
            0.6 * REM,
            SURFACE.gamma_multiply(a),
            BORDER.gamma_multiply(a),
            PANEL_BEVEL_TOP.gamma_multiply(a),
            PANEL_BEVEL_BOTTOM.gamma_multiply(a),
        );
    }
    let origin = r.min + vec2(0.8 * REM + BORDER_WIDTH, 0.5 * REM + BORDER_WIDTH);
    host.paint(ui.painter(), origin, &l, None);
    skin::name_node(ui, Rect::from_min_size(origin, vec2(tw, th)), &t.text);
}

impl CallWindow {
    /// Draws; video textures are looked up through `tex` by tile key (`p:<identity>`, `s:<sid>`).
    /// Returns what the viewer did. Called every frame; draws nothing while no window is up.
    pub fn show(
        ctx: &Context,
        state: &CallState,
        view: &mut CallView,
        tex: TexLookup<'_>,
    ) -> Vec<Intent> {
        let mut out = Vec::new();
        if !state.window_open() {
            // `close()` leaves fullscreen if the window holds it.
            if view.fullscreen {
                view.reset(&mut out);
            }
            view.epoch = None;
            return out;
        }
        let now_s = ctx.input(|i| i.time);
        view.sync(state, now_s, &mut out);
        if ctx.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_pressed()) {
            view.last_move_s = now_s;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            view.escape(&mut out);
        }
        let screen = ctx.content_rect();
        let theatre = view.layout == Layout::Theatre;
        // The side panel stays in theatre: it is something the viewer asked for and can close
        // again (the CSS says so beside `#pa-conf.theater`), and the bar centres over what is left.
        let side_w = if view.panel.is_some() { SIDE_W } else { 0.0 };
        let bar_visible =
            !theatre || view.popover.is_some() || now_s - view.last_move_s < THEATRE_IDLE_S;
        if theatre && bar_visible && view.popover.is_none() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(
                (THEATRE_IDLE_S - (now_s - view.last_move_s)).max(0.01),
            ));
        }
        let buttons = if theatre { 9 } else { 10 };
        let geo = bar_geo(screen, theatre, side_w, buttons);
        egui::Area::new(Id::unique("pa-call/window"))
            .order(Order::Foreground)
            .fixed_pos(screen.min)
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_clip_rect(screen);
                ui.painter().rect_filled(screen, 0.0, SURFACE);
                let (head_r, stage_r, side_r);
                if theatre {
                    head_r = Rect::NOTHING;
                    stage_r = Rect::from_min_max(
                        screen.min,
                        Pos2::new(screen.right() - side_w, screen.bottom()),
                    );
                    side_r = Rect::from_min_max(
                        Pos2::new(screen.right() - side_w, screen.top()),
                        screen.max,
                    );
                } else {
                    head_r = Rect::from_min_size(screen.min, vec2(screen.width(), HEAD_H));
                    stage_r = Rect::from_min_max(
                        Pos2::new(screen.left(), screen.top() + HEAD_H),
                        Pos2::new(screen.right() - side_w, geo.rect.top()),
                    );
                    side_r = Rect::from_min_max(
                        Pos2::new(screen.right() - side_w, screen.top() + HEAD_H),
                        Pos2::new(screen.right(), geo.rect.top()),
                    );
                }
                ui.allocate_rect(screen, Sense::hover());
                if !theatre {
                    head(ui, head_r, state, view, &mut out);
                }
                stage(ui, stage_r, state, view, tex, now_s, &mut out);
                if side_w > 0.0 {
                    side_panel(ui, side_r, state, view, &mut out);
                }
                effects(ui, stage_r, state);
                if bar_visible {
                    bar(ui, &geo, state, view, theatre, &mut out);
                } else {
                    view.bar_rect = Some(geo.rect);
                }
                toast(ui, screen, theatre, state);
            });
        popovers(ctx, state, view, theatre, &mut out);
        // Keep the toast fade and the reaction effects moving; idle otherwise.
        if state.toast.is_some() || !state.fx.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        }
        out
    }
}
