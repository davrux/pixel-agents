//! The emoji picker popover (emojiPicker.ts, MATRIX-67): search field, `Recent` row, nine
//! categories in an 8-column grid, arrow-key navigation, Escape and outside press close it. One
//! popover for both callers (the composer's `😊`, the message menu's `＋`); it owns nothing but
//! itself and hands the pick back.

use egui::{
    Area, Context, Frame, Id, Key, Margin, Modifiers, Order, Rect, ScrollArea, Stroke, vec2,
};
use pa_kit::tokens::*;
use pa_kit::{TextField, house_label};

use crate::emoji::{self, Body, COLS, Recents, SEARCH_MAX, Walk};
use crate::ui_util::{emoji_cell, place_in_panel};

/// What the picker did this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerEvent {
    /// Nothing.
    None,
    /// An emoji was picked (already saved to the recents). The picker has closed itself.
    Picked(String),
    /// The picker closed without a pick.
    Closed,
}

/// Picker state; open it with [`EmojiPicker::open`].
#[derive(Debug, Clone, Default)]
pub struct EmojiPicker {
    open: bool,
    query: String,
    /// The grid cell with the keyboard focus (`None` = the search field).
    focus: Option<usize>,
    want_search_focus: bool,
    /// Frames since opening (the opening press must not count as an outside press).
    age: u32,
}

/// Cell size, px.
const CELL: f32 = 38.0;

impl EmojiPicker {
    /// Opens (or, when already open, closes) the picker.
    pub fn toggle(&mut self) {
        if self.open {
            self.open = false;
        } else {
            self.open();
        }
    }

    /// Opens with an empty search.
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.focus = None;
        self.want_search_focus = true;
        self.age = 0;
    }

    /// Closes.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Is it showing.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Draws the popover next to `anchor` inside `panel` and reports what happened. The pick is
    /// saved to `recents` BEFORE it is returned.
    pub fn show(
        &mut self,
        ctx: &Context,
        id: Id,
        anchor: Rect,
        panel: Rect,
        recents: &mut Recents,
    ) -> PickerEvent {
        if !self.open {
            return PickerEvent::None;
        }
        self.age += 1;
        // The anchor scrolled out of the panel: give up (re-placed on scroll, closed when gone).
        if anchor.bottom() < panel.top() || anchor.top() > panel.bottom() {
            self.open = false;
            return PickerEvent::Closed;
        }
        // Escape closes and is consumed so nothing else navigates.
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.open = false;
            return PickerEvent::Closed;
        }
        let body = emoji::body(&self.query, &recents.0);
        let cells: Vec<(String, String)> = body.cells().into_iter().cloned().collect();
        let mut picked: Option<String> = None;

        // Keys: Enter in the search field, arrow walk in the grid.
        let search_id = id.with("search");
        let search_focused = ctx.memory(|m| m.has_focus(search_id));
        if search_focused {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                picked = emoji::enter_pick(&self.query, &recents.0);
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown))
                && !cells.is_empty()
            {
                self.focus = Some(0);
                ctx.memory_mut(|m| m.surrender_focus(search_id));
            }
        } else if let Some(at) = self.focus {
            for (key, walk) in [
                (Key::ArrowRight, Walk::Right),
                (Key::ArrowLeft, Walk::Left),
                (Key::ArrowDown, Walk::Down),
                (Key::ArrowUp, Walk::Up),
            ] {
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                    match emoji::walk(at, cells.len(), walk) {
                        Some(n) => self.focus = Some(n),
                        None => {
                            self.focus = None;
                            self.want_search_focus = true;
                        }
                    }
                    break;
                }
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
                && let Some(c) = cells.get(at)
            {
                picked = Some(c.0.clone());
            }
        }

        let size_id = id.with("size");
        let known: Option<egui::Vec2> = ctx.data(|d| d.get_temp(size_id));
        let size = known.unwrap_or(vec2(8.0 * CELL + 24.0, 300.0));
        let pos = place_in_panel(anchor, size, panel, true);
        let query_before = self.query.clone();
        let focus = self.focus;
        let want_search = std::mem::take(&mut self.want_search_focus);
        let mut hover_pick: Option<String> = None;
        let area = Area::new(id)
            .order(Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(BORDER_WIDTH, BORDER))
                    .corner_radius(PANEL_RADIUS)
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(8.0 * CELL + 4.0);
                        let tf = TextField {
                            placeholder: "Search \u{2014} or paste any emoji".into(),
                            max_utf16: Some(SEARCH_MAX),
                            label: "Search emoji".into(),
                            ..TextField::default()
                        };
                        let (_, out) = tf.show_with(
                            ui,
                            &mut self.query,
                            pa_kit::FieldLayout {
                                id: Some(search_id),
                                width: Some(8.0 * CELL),
                            },
                        );
                        if want_search {
                            out.response.request_focus();
                        }
                        ui.add_space(6.0);
                        ScrollArea::vertical()
                            .max_height(8.0 * CELL)
                            .auto_shrink([false, true])
                            .show(ui, |ui| match &body {
                                Body::Nothing(line) => {
                                    house_label(ui, line, 16.0, MUTED);
                                }
                                Body::Sections(sections) => {
                                    let mut index = 0usize;
                                    for s in sections {
                                        house_label(ui, &s.label, 15.0, DIM);
                                        for row in s.entries.chunks(COLS) {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                                                for (e, k) in row {
                                                    let r = emoji_cell(
                                                        ui,
                                                        e,
                                                        CELL,
                                                        focus == Some(index),
                                                        k,
                                                    );
                                                    if focus == Some(index) {
                                                        r.scroll_to_me(None);
                                                    }
                                                    if r.clicked() {
                                                        hover_pick = Some(e.clone());
                                                    }
                                                    index += 1;
                                                }
                                            });
                                        }
                                        ui.add_space(4.0);
                                    }
                                }
                            });
                    });
            });
        let rect = area.response.rect;
        if known != Some(rect.size()) {
            ctx.data_mut(|d| d.insert_temp(size_id, rect.size()));
            ctx.request_repaint();
        }
        if self.query != query_before {
            self.focus = None;
        }
        if picked.is_none() {
            picked = hover_pick;
        }
        if let Some(e) = picked {
            // Saved BEFORE the pick is acted on.
            recents.push(&e);
            self.open = false;
            return PickerEvent::Picked(e);
        }
        // A press outside the popover and its anchor closes it.
        if self.age > 1 {
            let outside = ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !rect.contains(p) && !anchor.contains(p))
            });
            if outside {
                self.open = false;
                return PickerEvent::Closed;
            }
        }
        PickerEvent::None
    }
}
