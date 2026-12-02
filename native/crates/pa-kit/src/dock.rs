//! Docked side windows (left Matrix, right Mumble) and the layout contract of `index.html`:
//! `--pa-dock-l`, `--pa-dock-r` are the open windows' widths and the game occupies what remains.
//!
//! Width = `clamp(desired, min = minRem * rem, max = max(min, 0.34 * windowWidth))`, re-evaluated
//! every frame from the DESIRED width, so a window that was squeezed by a small window gets its
//! width back when the window grows ("reflow"). A drag grip 0.45 rem wide sits on the inner edge
//! (red on hover and drag): on the left window dx grows it, on the right dx shrinks it.

use egui::{
    Align, Area, Color32, Context, CursorIcon, Frame, Id, Layout, Margin, Order, Pos2, Rect, Sense,
    Ui, vec2,
};

use crate::tokens::*;

/// Geometry of one docked window (`ui/dockWindow.ts`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockSpec {
    /// Default width, rem.
    pub default_rem: f32,
    /// Minimum width, rem.
    pub min_rem: f32,
    /// `compact` is on below this width, rem.
    pub compact_below_rem: f32,
}

/// The Matrix window (`pa-mx-win`): left, default 26 rem, min 20, compact below 23.
pub const MATRIX_DOCK: DockSpec = DockSpec {
    default_rem: 26.0,
    min_rem: 20.0,
    compact_below_rem: 23.0,
};
/// The Mumble window (`pa-mb-win`): right, default 24 rem, min 18, compact below 21.
pub const MUMBLE_DOCK: DockSpec = DockSpec {
    default_rem: 24.0,
    min_rem: 18.0,
    compact_below_rem: 21.0,
};
/// The grip's width, 0.45 rem.
pub const GRIP_WIDTH: f32 = 0.45 * REM;
/// The share of the window a dock may take at most.
pub const MAX_SHARE: f32 = 0.34;

/// The width a window gets for a desired width and a window width.
pub fn dock_width(desired: f32, spec: DockSpec, window_width: f32) -> f32 {
    let min = spec.min_rem * REM;
    let max = min.max(MAX_SHARE * window_width);
    desired.clamp(min, max)
}

/// `--pa-hud-gap`: the width left for the game column.
pub fn hud_gap(window_width: f32, dock_l: f32, dock_r: f32, side_panel: f32) -> f32 {
    window_width - dock_l - dock_r - side_panel
}

/// Docked side windows (left Matrix, right Mumble).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Dock {
    /// Left dock DESIRED width px, `None` = closed.
    pub left: Option<f32>,
    /// Right dock DESIRED width px, `None` = closed.
    pub right: Option<f32>,
    /// A grip is being dragged: the owner persists the widths when this turns false. Cleared by
    /// [`Self::show`]; with the per-side calls the frame's owner clears it first.
    pub dragging: bool,
}

impl Dock {
    /// Effective widths `(left, right)` for a window width, 0 for a closed window.
    pub fn effective(&self, window_width: f32) -> (f32, f32) {
        (
            self.left
                .map_or(0.0, |d| dock_width(d, MATRIX_DOCK, window_width)),
            self.right
                .map_or(0.0, |d| dock_width(d, MUMBLE_DOCK, window_width)),
        )
    }

    /// Whether the left window is in its `compact` state.
    pub fn left_compact(&self, window_width: f32) -> bool {
        self.effective(window_width).0 < MATRIX_DOCK.compact_below_rem * REM && self.left.is_some()
    }

    /// Whether the right window is in its `compact` state.
    pub fn right_compact(&self, window_width: f32) -> bool {
        self.effective(window_width).1 < MUMBLE_DOCK.compact_below_rem * REM && self.right.is_some()
    }

    /// Lays out both docks in one call and returns the remaining central rect for the world.
    ///
    /// The windows are fixed-position areas on the middle layer (below popovers, modals and
    /// tooltips), full height, flush with their screen edge.
    ///
    /// This draws BOTH open sides, so it is for a caller that owns both. Two owners that each
    /// have one side call [`Self::show_left`] and [`Self::show_right`]: calling this twice in a
    /// frame, each time with an empty closure for the other side, paints that side's empty
    /// window over the one already drawn (which is how the Matrix window went blank whenever
    /// the Mumble window was open).
    pub fn show(
        &mut self,
        ctx: &Context,
        left: impl FnOnce(&mut Ui),
        right: impl FnOnce(&mut Ui),
    ) -> Rect {
        self.dragging = false;
        self.show_left(ctx, left);
        self.show_right(ctx, right);
        self.central(ctx)
    }

    /// The rect the open docks leave for the world.
    pub fn central(&self, ctx: &Context) -> Rect {
        let screen = ctx.content_rect();
        let (l, r) = self.effective(screen.width());
        Rect::from_min_max(
            Pos2::new(screen.left() + l, screen.top()),
            Pos2::new(screen.right() - r, screen.bottom()),
        )
    }

    /// Draws the left window if it is open. A drag of its grip resizes it and sets
    /// [`Self::dragging`], which the frame's owner clears before the docks are drawn.
    pub fn show_left(&mut self, ctx: &Context, contents: impl FnOnce(&mut Ui)) {
        let Some(d) = self.left else { return };
        let screen = ctx.content_rect();
        let window_w = screen.width();
        // `width` is the content box: the border facing the game is drawn outside it, over the
        // game's edge, exactly as the original's window overlaps its column by 2 px.
        let w = dock_width(d, MATRIX_DOCK, window_w);
        let rect = Rect::from_min_size(screen.min, vec2(w + BORDER_WIDTH, screen.height()));
        let mut dragging = false;
        let dx = dock_window(ctx, "pa-kit/dock-l", rect, true, &mut dragging, contents);
        self.dragging |= dragging;
        if dx != 0.0 {
            self.left = Some(dock_width(w + dx, MATRIX_DOCK, window_w));
        }
    }

    /// Draws the right window if it is open; see [`Self::show_left`].
    pub fn show_right(&mut self, ctx: &Context, contents: impl FnOnce(&mut Ui)) {
        let Some(d) = self.right else { return };
        let screen = ctx.content_rect();
        let window_w = screen.width();
        let w = dock_width(d, MUMBLE_DOCK, window_w);
        let rect = Rect::from_min_size(
            Pos2::new(screen.right() - w - BORDER_WIDTH, screen.top()),
            vec2(w + BORDER_WIDTH, screen.height()),
        );
        let mut dragging = false;
        let dx = dock_window(ctx, "pa-kit/dock-r", rect, false, &mut dragging, contents);
        self.dragging |= dragging;
        if dx != 0.0 {
            // A right window's grip is on its left edge: moving right shrinks it.
            self.right = Some(dock_width(w - dx, MUMBLE_DOCK, window_w));
        }
    }
}

fn dock_window(
    ctx: &Context,
    id: &'static str,
    rect: Rect,
    left_window: bool,
    dragging: &mut bool,
    add_contents: impl FnOnce(&mut Ui),
) -> f32 {
    let mut dx = 0.0;
    Area::new(Id::unique(id))
        .order(Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            ui.set_clip_rect(rect);
            // `.pa-panel.pa-window`: flush with its edge of the screen, so the only border is the
            // one facing the game (`border-top:0; border-bottom:0` and the outer side's too), with
            // `box-shadow:0 0 20px rgba(0,0,0,.5)` falling onto the game.
            let frame = Frame::new()
                .fill(SURFACE)
                .inner_margin(if left_window {
                    Margin {
                        left: 0,
                        right: BORDER_WIDTH as i8,
                        top: 0,
                        bottom: 0,
                    }
                } else {
                    Margin {
                        left: BORDER_WIDTH as i8,
                        right: 0,
                        top: 0,
                        bottom: 0,
                    }
                })
                .shadow(egui::Shadow {
                    offset: [0, 0],
                    blur: 20,
                    spread: 0,
                    color: Color32::from_black_alpha(128),
                });
            frame.show(ui, |ui| {
                let inner = rect.size() - vec2(BORDER_WIDTH, 0.0);
                ui.set_min_size(inner);
                ui.set_max_size(inner);
                let edge = if left_window {
                    Rect::from_min_max(Pos2::new(rect.right() - BORDER_WIDTH, rect.top()), rect.max)
                } else {
                    Rect::from_min_max(
                        rect.min,
                        Pos2::new(rect.left() + BORDER_WIDTH, rect.bottom()),
                    )
                };
                ui.painter().rect_filled(edge, 0.0, BORDER);
                add_contents(ui);
                // After the contents, so the grip is ABOVE them: its red is not painted over by
                // the panel's own grounds (it showed in the head only), and a list that scrolls
                // by dragging does not take the press meant for it.
                dx = grip(ui, left_window, dragging);
            });
        });
    dx
}

/// The drag grip on the inner edge; returns the pointer's dx this frame.
fn grip(ui: &mut Ui, left_window: bool, dragging: &mut bool) -> f32 {
    let r = ui.max_rect();
    let rect = if left_window {
        Rect::from_min_max(
            Pos2::new(r.right() - GRIP_WIDTH, r.top()),
            Pos2::new(r.right(), r.bottom()),
        )
    } else {
        Rect::from_min_max(
            Pos2::new(r.left(), r.top()),
            Pos2::new(r.left() + GRIP_WIDTH, r.bottom()),
        )
    };
    let resp = ui.interact(rect, ui.scope_id().with("grip"), Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        let c = Color32::from_rgba_unmultiplied(
            0xc5,
            0x1a,
            0x1b,
            if resp.dragged() { 230 } else { 160 },
        );
        ui.painter()
            .rect_filled(rect.shrink2(vec2(2.0, 0.0)), 0.0, c);
    }
    if resp.dragged() {
        *dragging = true;
    }
    resp.drag_delta().x
}

/// The chrome of a docked window, drawn inside the closure [`Dock::show`] hands out: `.pa-head`
/// (the title and the `.pa-x` close chip, `padding:0.75rem 0.85rem 0.65rem`, a 2 px rule under
/// it) over `.pa-body` (`padding:0.85rem 0.9rem 1rem`), which takes the rest of the column.
/// `compact` is the window's `.pa-compact` state: the same chrome with less padding, never
/// smaller type. Returns `true` when the close chip was clicked.
pub fn dock_panel(ui: &mut Ui, title: &str, compact: bool, body: impl FnOnce(&mut Ui)) -> bool {
    let mut closed = false;
    let full = ui.max_rect();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let head_pad = if compact {
        Margin {
            left: 10,
            right: 10,
            top: 8,
            bottom: 8,
        }
    } else {
        Margin {
            left: 17,
            right: 17,
            top: 15,
            bottom: 13,
        }
    };
    let head = Frame::new().inner_margin(head_pad).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // The title is centred against the 38 px close chip (`align-items:center`).
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), 1.7 * REM + 2.0 * BORDER_WIDTH),
            Layout::left_to_right(Align::Center),
            |ui| {
                crate::user_text::house_title(ui, title, 1.3 * REM, TEXT_BRIGHT);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if crate::widgets::close_chip(ui).clicked() {
                        closed = true;
                    }
                });
            },
        );
    });
    // `border-bottom:2px solid #0a0908; box-shadow:inset 0 -1px 0 #2c2a28`.
    let r = head.response.rect;
    let rule = Rect::from_min_max(
        Pos2::new(full.left(), r.bottom()),
        Pos2::new(full.right(), r.bottom() + BORDER_WIDTH),
    );
    ui.painter().rect_filled(
        Rect::from_min_max(
            Pos2::new(full.left(), r.bottom() - 1.0),
            Pos2::new(full.right(), r.bottom()),
        ),
        0.0,
        crate::widgets::SEPARATOR,
    );
    ui.painter().rect_filled(rule, 0.0, BORDER);
    ui.add_space(BORDER_WIDTH);
    let body_pad = if compact {
        Margin {
            left: 10,
            right: 10,
            top: 10,
            bottom: 12,
        }
    } else {
        Margin {
            left: 18,
            right: 18,
            top: 17,
            bottom: 20,
        }
    };
    let rest = Rect::from_min_max(Pos2::new(full.left(), ui.cursor().top()), full.max);
    let inner = Rect::from_min_max(
        rest.min + vec2(f32::from(body_pad.left), f32::from(body_pad.top)),
        rest.max - vec2(f32::from(body_pad.right), f32::from(body_pad.bottom)),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(rest.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing = vec2(8.0, 6.0);
    body(&mut child);
    ui.allocate_rect(rest, Sense::hover());
    closed
}
