//! A virtualised list: variable row heights keyed by a stable row key, only the visible rows are
//! built, the first visible row stays where it is when rows are inserted above it (prepending
//! history), and a list that was at the bottom stays at the bottom while it grows.

use std::collections::HashMap;

use egui::{Pos2, Rect, ScrollArea, Ui, UiBuilder, vec2};

/// Height assumed for a row that has not been measured yet.
pub const ESTIMATED_ROW_HEIGHT: f32 = 28.0;

/// Layout state of a [`VirtualList`] that callers neither read nor write (a field of its own so
/// `VirtualList { stick_to_bottom: true, ..Default::default() }` stays possible).
#[derive(Debug, Clone)]
pub struct ListState {
    offsets: Vec<f32>,
    sig: u64,
    dirty: bool,
    anchor: Option<(u64, f32)>,
    last_offset: f32,
    last_total: f32,
    last_viewport: f32,
    pending: Option<f32>,
}

impl Default for ListState {
    fn default() -> Self {
        ListState {
            offsets: Vec::new(),
            sig: 0,
            dirty: true,
            anchor: None,
            last_offset: 0.0,
            last_total: 0.0,
            last_viewport: 0.0,
            pending: None,
        }
    }
}

/// Virtualised list: variable heights, stick-to-bottom, anchor on prepend.
#[derive(Debug, Clone)]
pub struct VirtualList {
    /// Measured row heights (by stable row key).
    pub heights: HashMap<u64, f32>,
    /// Stick to the bottom while at the bottom.
    pub stick_to_bottom: bool,
    /// Height of a row nobody measured yet.
    pub estimate: f32,
    /// Rows built by the last `show` (tests assert it stays small).
    pub built_last_frame: usize,
    /// Internal layout state.
    pub st: ListState,
}

impl Default for VirtualList {
    fn default() -> Self {
        VirtualList {
            heights: HashMap::new(),
            stick_to_bottom: false,
            estimate: ESTIMATED_ROW_HEIGHT,
            built_last_frame: 0,
            st: ListState::default(),
        }
    }
}

fn signature(keys: &[u64]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ keys.len() as u64;
    for k in keys {
        h = (h ^ k).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

impl VirtualList {
    /// Scrolls to `y` px from the top on the next `show`.
    pub fn scroll_to(&mut self, y: f32) {
        self.st.pending = Some(y.max(0.0));
    }

    /// Current scroll offset, px from the top (as of the last `show`).
    pub fn offset(&self) -> f32 {
        self.st.last_offset
    }

    /// Total content height for the last laid-out keys.
    pub fn total_height(&self) -> f32 {
        self.st.offsets.last().copied().unwrap_or(0.0)
    }

    fn rebuild(&mut self, keys: &[u64]) {
        self.st.offsets.clear();
        self.st.offsets.reserve(keys.len() + 1);
        let mut y = 0.0;
        self.st.offsets.push(0.0);
        for k in keys {
            y += self.heights.get(k).copied().unwrap_or(self.estimate);
            self.st.offsets.push(y);
        }
    }

    /// Index of the row containing offset `y`.
    fn row_at(&self, y: f32) -> usize {
        let n = self.st.offsets.len().saturating_sub(1);
        self.st
            .offsets
            .partition_point(|o| *o <= y)
            .saturating_sub(1)
            .min(n.saturating_sub(1))
    }

    /// Shows rows `keys` (stable keys, in order), drawing only the visible ones with `row`.
    pub fn show(&mut self, ui: &mut Ui, keys: &[u64], mut row: impl FnMut(&mut Ui, usize)) {
        let sig = signature(keys);
        let changed = sig != self.st.sig || self.st.offsets.len() != keys.len() + 1;
        let mut forced: Option<f32> = None;
        if changed || self.st.dirty {
            let was_at_bottom = self.st.last_offset + self.st.last_viewport
                >= self.st.last_total - 1.0
                && self.st.last_total > 0.0;
            self.rebuild(keys);
            self.st.sig = sig;
            self.st.dirty = false;
            if self.stick_to_bottom && (was_at_bottom || self.st.last_total == 0.0) {
                // egui's own `stick_to_bottom` keeps the end in view while content grows.
            } else if let Some((k, rel)) = self.st.anchor
                && let Some(i) = keys.iter().position(|x| *x == k)
            {
                let want = (self.st.offsets[i] - rel).max(0.0);
                if (want - self.st.last_offset).abs() > 0.5 {
                    forced = Some(want);
                }
            }
        }
        let forced = self.st.pending.take().or(forced);
        let mut area = ScrollArea::vertical()
            .auto_shrink([false, false])
            .animated(false)
            .stick_to_bottom(self.stick_to_bottom);
        if let Some(y) = forced {
            area = area.vertical_scroll_offset(y);
        }
        let total = self.total_height();
        let out = area.show_viewport(ui, |ui, viewport| {
            ui.set_height(total);
            let width = ui.available_width();
            let mut built = 0;
            let mut measured: Vec<(u64, f32)> = Vec::new();
            if !keys.is_empty() {
                let first = self.row_at(viewport.top());
                for i in first..keys.len() {
                    if self.st.offsets[i] > viewport.bottom() {
                        break;
                    }
                    let top = ui.min_rect().top() + self.st.offsets[i];
                    let rect = Rect::from_min_size(
                        Pos2::new(ui.min_rect().left(), top),
                        vec2(width, f32::INFINITY),
                    );
                    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
                    row(&mut child, i);
                    let h = child.min_rect().height().ceil().max(1.0);
                    measured.push((keys[i], h));
                    built += 1;
                }
            }
            self.built_last_frame = built;
            measured
        });
        let mut reflow = false;
        for (k, h) in out.inner {
            if self.heights.get(&k).is_none_or(|old| (old - h).abs() > 0.4) {
                self.heights.insert(k, h);
                reflow = true;
            }
        }
        if reflow {
            self.st.dirty = true;
            ui.ctx().request_repaint();
        }
        let offset = out.state.clamped_offset().y;
        self.st.last_offset = offset;
        self.st.last_total = out.content_size.y;
        self.st.last_viewport = out.inner_rect.height();
        if !keys.is_empty() {
            let i = self.row_at(offset);
            if i < keys.len() {
                self.st.anchor = Some((keys[i], self.st.offsets[i] - offset));
            }
        }
    }
}
