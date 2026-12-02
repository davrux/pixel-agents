//! Drawing the chat panel (UI-52, UI-57): the log with selection and links, the input row, the
//! close chip, the resize grip and the idle fade. The panel is an egui `Area` anchored bottom-left
//! above the HUD strip.

use egui::{
    Align2, Area, Color32, Context, CursorIcon, Frame, Id, Key, Margin, Modifiers, Order, Rect,
    ScrollArea, Sense, Stroke, Ui, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{
    FieldLayout, FieldLook, KitIntent, SelectionScope, TextField, UserTextOpts, user_text_in,
};
use pa_text::{RichText, SpanStyle};

use super::{ChatState, Line, MIN_LOG_HEIGHT, MIN_WIDTH, Now, PLACEHOLDER};
use crate::Intent;
use crate::linkify::linkify;

/// What the panel needs to know about its surroundings.
#[derive(Debug, Clone, Copy)]
pub struct ChatView {
    /// The viewer is a global admin (the command registry filter).
    pub is_admin: bool,
    /// `viewerIdentity` has arrived (`/matrix` before it says "still connecting").
    pub identity_known: bool,
    /// Clocks.
    pub now: Now,
    /// Width of the left docked window, px (`--pa-dock-l`).
    pub dock_l: f32,
    /// The widest the panel may be: `min(46vw, hud-gap - 1rem)`.
    pub max_width: f32,
}

/// Height reserved for the HUD strip: panels start above it (`--pa-hud-bottom`, 3.1 rem).
pub const HUD_BOTTOM: f32 = 3.1 * REM;
/// The resize grip's side: 1.1 rem plus its 2 px border.
pub const GRIP: f32 = 1.1 * REM + 2.0;

/// `#pa-chatinput`: 1.05 rem type, padding 0.5 by 0.7 rem (45 px tall).
const INPUT_LOOK: FieldLook = FieldLook {
    font: 21.0,
    pad: vec2(14.0, 10.0),
};

const LOG_FILL: Color32 = Color32::from_rgba_premultiplied(20, 19, 18, 184);

/// The input's egui id (so the host and tests can reach it).
pub fn input_id() -> Id {
    Id::unique("pa-ui-hud/chat-input")
}

/// The rich text of one log line: `HH:MM`, bold `from:` and the linkified text, or an italic
/// system line.
pub fn line_text(l: &Line) -> RichText {
    let mut rt = RichText::default();
    let ts_color = Some([DIM.r(), DIM.g(), DIM.b(), 255]);
    if l.system {
        let style = SpanStyle {
            italic: true,
            color: Some([MUTED.r(), MUTED.g(), MUTED.b(), 255]),
            ..SpanStyle::default()
        };
        rt.push(
            l.ts.clone(),
            SpanStyle {
                color: ts_color,
                ..style.clone()
            },
        );
        rt.push(format!(" {}", l.text), style);
        return rt;
    }
    rt.push(
        l.ts.clone(),
        SpanStyle {
            color: ts_color,
            ..SpanStyle::default()
        },
    );
    rt.push(" ", SpanStyle::default());
    rt.push(
        format!("{}:", l.from),
        SpanStyle {
            bold: true,
            color: Some([LINK.r(), LINK.g(), LINK.b(), 255]),
            ..SpanStyle::default()
        },
    );
    rt.push(" ", SpanStyle::default());
    for seg in linkify(&l.text) {
        rt.push(
            seg.text,
            SpanStyle {
                link: seg.link,
                ..SpanStyle::default()
            },
        );
    }
    rt
}

fn key(ctx: &Context, k: Key) -> bool {
    ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k))
}

/// Draws the panel (nothing while closed) and returns what leaves it.
pub fn show_chat(ctx: &Context, st: &mut ChatState, v: &ChatView) -> Vec<Intent> {
    let mut out = Vec::new();
    if !st.open {
        st.focused = false;
        return out;
    }
    let screen = ctx.content_rect();
    let input_id = input_id();
    let mut kit: Vec<KitIntent> = Vec::new();

    // Keys that belong to the input while it has focus: taken before the TextEdit can see them
    // (Tab would move the focus, Escape would be ignored), and never reach the game.
    let had_focus = ctx.memory(|m| m.has_focus(input_id));
    if had_focus {
        if key(ctx, Key::Enter) {
            out.extend(st.submit(v.is_admin, v.identity_known, v.now));
        }
        if key(ctx, Key::ArrowUp) {
            st.nav_history(-1);
        }
        if key(ctx, Key::ArrowDown) {
            st.nav_history(1);
        }
        if key(ctx, Key::Tab) {
            st.autocomplete(v.is_admin, v.now);
        }
        if key(ctx, Key::Escape) {
            st.escape();
            ctx.memory_mut(|m| m.surrender_focus(input_id));
        }
        // Typing is activity.
        if ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)))
        }) {
            st.bump(v.now);
        }
    }
    if st.want_focus {
        // Asked for until it took (a new area is laid out invisibly first), at most a few frames.
        let tries_id = Id::unique("pa-ui-hud/chat-focus-tries");
        let tries: u8 = ctx.data(|d| d.get_temp(tries_id)).unwrap_or(0);
        if had_focus || tries >= 4 {
            st.want_focus = false;
            ctx.data_mut(|d| d.remove_temp::<u8>(tries_id));
        } else {
            ctx.data_mut(|d| d.insert_temp(tries_id, tries + 1));
            ctx.memory_mut(|m| m.request_focus(input_id));
            ctx.request_repaint();
        }
    }

    let width = st
        .width
        .clamp(MIN_WIDTH.min(v.max_width), screen.width() * 0.9)
        .min(v.max_width.max(MIN_WIDTH));
    let log_h = st.log_height.clamp(MIN_LOG_HEIGHT, screen.height() * 0.8);
    let hover_id = Id::unique("pa-ui-hud/chat-hover");
    let was_hot: bool = ctx.data(|d| d.get_temp(hover_id)).unwrap_or(false);
    let target = st.opacity_target(v.now.mono_ms, was_hot || had_focus);
    let opacity = ctx.animate_value_with_time(Id::unique("pa-ui-hud/chat-fade"), target, 0.8);
    if let Some(ms) = st.fade_in_ms(v.now.mono_ms) {
        ctx.request_repaint_after(std::time::Duration::from_millis(ms.ceil() as u64 + 1));
    }

    let mut grip_delta = egui::Vec2::ZERO;
    let mut close = false;
    let area = Area::new(Id::unique("pa-ui-hud/chat"))
        .order(Order::Middle)
        .anchor(Align2::LEFT_BOTTOM, vec2(0.5 * REM + v.dock_l, -HUD_BOTTOM))
        .show(ctx, |ui| {
            ui.set_opacity(opacity.max(0.0));
            ui.set_width(width);
            ui.spacing_mut().item_spacing = vec2(0.35 * REM, 0.35 * REM);
            let log_rect = log(ui, st, width, log_h, &mut kit);
            ui.horizontal(|ui| {
                // The close button is a `<button>`, which sizes by its border box: 1.7 rem wide.
                let chip_w = crate::look::CLOSE_BUTTON;
                let (_, _) = TextField {
                    placeholder: PLACEHOLDER.to_owned(),
                    max_utf16: Some(pa_shared::consts::CHAT_MAX_UTF16),
                    password: false,
                    label: "Chat message".to_owned(),
                }
                .show_look(
                    ui,
                    &mut st.input,
                    FieldLayout {
                        id: Some(input_id),
                        width: Some(width - chip_w - 0.35 * REM),
                    },
                    INPUT_LOOK,
                );
                // `#pa-chatrow .pa-x{height:auto}` stretches it to the input's height.
                let h = INPUT_LOOK.font + 2.0 * INPUT_LOOK.pad.y + 2.0 * BORDER_WIDTH;
                if crate::look::close_button(ui, vec2(chip_w, h))
                    .on_hover_text("Close chat")
                    .clicked()
                {
                    close = true;
                }
            });
            // The resize grip sits on the box's top-right corner.
            let top = log_rect.top();
            let grip = Rect::from_min_size(
                egui::pos2(log_rect.left() + width - GRIP, top),
                vec2(GRIP, GRIP),
            );
            let r = ui.interact(grip, Id::unique("pa-ui-hud/chat-grip"), Sense::drag());
            let hot = r.hovered() || r.dragged();
            if hot {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeNeSw);
            }
            // `border-top` and `border-right`, 2 px, with the top-right corner rounded 0.4 rem;
            // `opacity: 0.6`, and 1 in the link colour while hovered.
            let c = if hot { LINK } else { DIM.gamma_multiply(0.6) };
            let radius = 0.4 * REM;
            let (x, y) = (grip.right() - 1.0, grip.top() + 1.0);
            let mut path = vec![egui::pos2(grip.left(), y)];
            for i in 0..=8 {
                let a = std::f32::consts::FRAC_PI_2 * i as f32 / 8.0;
                path.push(egui::pos2(
                    x - (radius - 1.0) + (radius - 1.0) * a.sin(),
                    y + (radius - 1.0) - (radius - 1.0) * a.cos(),
                ));
            }
            path.push(egui::pos2(x, grip.bottom()));
            ui.painter()
                .add(egui::Shape::line(path, Stroke::new(BORDER_WIDTH, c)));
            if r.dragged() {
                grip_delta = r.drag_delta();
            }
        });
    if close {
        st.close_panel();
    }
    // Dragging up makes the log taller, to the right makes the panel wider.
    if grip_delta != egui::Vec2::ZERO {
        st.width = (st.width + grip_delta.x).clamp(MIN_WIDTH, screen.width() * 0.9);
        st.log_height = (st.log_height - grip_delta.y).clamp(MIN_LOG_HEIGHT, screen.height() * 0.8);
        st.bump(v.now);
    }
    let hot = area.response.contains_pointer();
    if hot != was_hot {
        ctx.data_mut(|d| d.insert_temp(hover_id, hot));
        ctx.request_repaint();
    }
    if hot {
        st.bump(v.now);
    }
    st.clamp_input();
    st.focused = ctx.memory(|m| m.has_focus(input_id));
    if st.focused {
        // egui moves the focus on Tab and drops it on Escape at the start of the next frame unless
        // the focused widget says it wants those keys. It must be said AFTER the `TextEdit` has
        // said its own (which wants neither), because the last word in a frame is the one that holds.
        ctx.memory_mut(|m| {
            m.set_focus_lock_filter(
                input_id,
                egui::EventFilter {
                    tab: true,
                    escape: true,
                    horizontal_arrows: false,
                    vertical_arrows: true,
                },
            );
        });
    }
    out.extend(kit.into_iter().map(Intent::Kit));
    out
}

/// The scrolling log; returns its rect.
fn log(ui: &mut Ui, st: &mut ChatState, width: f32, height: f32, kit: &mut Vec<KitIntent>) -> Rect {
    let frame = Frame::new()
        .fill(LOG_FILL)
        .stroke(Stroke::new(BORDER_WIDTH, BORDER))
        .corner_radius(0.45 * REM)
        // `padding: 0.45rem 0.6rem`.
        .inner_margin(Margin::symmetric(12, 9));
    let sid = Id::unique("pa-ui-hud/chat-scope");
    let force = std::mem::take(&mut st.force_bottom);
    let out = frame.show(ui, |ui| {
        ui.set_width(width - 2.0 * BORDER_WIDTH - 24.0);
        ui.set_height(height);
        let mut scope: SelectionScope = ui.data(|d| d.get_temp(sid)).unwrap_or_default();
        scope.begin_frame();
        let area = ScrollArea::vertical()
            .id_salt("pa-ui-hud/chat-log")
            .auto_shrink([false, false])
            .stick_to_bottom(true);
        area.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.1 * REM;
            let opts = UserTextOpts {
                size: 20.0,
                line_height: 27.0,
                ..UserTextOpts::default()
            };
            for (i, l) in st.lines.iter().enumerate() {
                user_text_in(ui, &mut scope, i, &line_text(l), &opts, kit);
            }
            // A system line always shows (a line from somebody else only follows a log that is
            // already at the bottom: `stick_to_bottom`).
            if force {
                ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
            }
        });
        scope.finish(ui, kit);
        ui.data_mut(|d| d.insert_temp(sid, scope));
    });
    let r = out.response.rect;
    // `inset 0 2px 0 #292725, inset 0 -3px 0 #030303`.
    crate::look::inset_bars(
        ui.painter(),
        r,
        0.45 * REM,
        PANEL_BEVEL_TOP,
        PANEL_BEVEL_BOTTOM,
    );
    r
}
