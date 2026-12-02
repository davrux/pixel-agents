//! The scroll model of the timeline (timeline.ts:1288-1484, MATRIX-50/51): "at bottom" is within
//! 24 px; a pinned reader stays pinned while rows arrive and rows load; otherwise the topmost
//! visible row keeps its offset when rows are inserted above it (back-pagination); sending pins
//! the reader to the newest message; and the top element within 300 px of the view asks for
//! another page. Pure arithmetic over measured row heights, so it is tested without a window.

use std::collections::HashMap;

/// "At the bottom" means closer than this, px.
pub const BOTTOM_EPS: f32 = 24.0;
/// The top element this close to the view asks for the next page, px.
pub const PAGINATE_MARGIN: f32 = 300.0;
/// Height assumed for an item nobody measured yet.
pub const ESTIMATE: f32 = 36.0;

/// `scrollHeight - scrollTop - clientHeight < 24`.
pub fn is_at_bottom(offset: f32, viewport: f32, total: f32) -> bool {
    total - offset - viewport < BOTTOM_EPS
}

/// The scroll bookkeeping for one list of keyed items.
#[derive(Debug, Clone)]
pub struct ScrollModel {
    heights: HashMap<u64, f32>,
    keys: Vec<u64>,
    /// Which items are message rows (anchors are rows).
    is_row: Vec<bool>,
    offsets: Vec<f32>,
    /// Scroll offset as of the last frame.
    pub offset: f32,
    /// Viewport height as of the last frame.
    pub viewport: f32,
    /// Content height as of the last frame (what "at bottom" was judged against).
    pub total: f32,
    /// The row the reader is looking at and where its top sits relative to the viewport top.
    anchor: Option<(u64, f32)>,
    /// A pin is pending (`forceBottom`).
    pin: bool,
    /// The last frame left the reader at the bottom (`stickToBottom`).
    stick: bool,
    dirty: bool,
}

impl Default for ScrollModel {
    fn default() -> Self {
        ScrollModel::new()
    }
}

impl ScrollModel {
    /// A model that lands the first layout at the newest message (opening always does).
    pub fn new() -> ScrollModel {
        ScrollModel {
            heights: HashMap::new(),
            keys: Vec::new(),
            is_row: Vec::new(),
            offsets: vec![0.0],
            offset: 0.0,
            viewport: 0.0,
            total: 0.0,
            anchor: None,
            pin: true,
            stick: true,
            dirty: true,
        }
    }

    /// A different room is about to be drawn: forget everything and land at the newest message.
    pub fn reset(&mut self) {
        *self = ScrollModel::new();
    }

    /// "I just sent something — show it to me": pins even when reading history.
    pub fn pin_to_bottom(&mut self) {
        self.pin = true;
        self.stick = true;
    }

    /// The reader asked to be elsewhere: nothing is pinned or sticky any more.
    pub fn unpin(&mut self) {
        self.pin = false;
        self.stick = false;
    }

    /// Whether the reader is, or is about to be, at the bottom.
    pub fn keep_bottom(&self) -> bool {
        self.stick || self.pin || is_at_bottom(self.offset, self.viewport, self.total)
    }

    /// A pin is pending and not yet fulfilled.
    pub fn pinned(&self) -> bool {
        self.pin
    }

    /// The row the reader is looking at.
    pub fn anchor_key(&self) -> Option<u64> {
        self.anchor.map(|a| a.0)
    }

    /// Records the measured height of an item. Returns `true` when it changed the layout.
    pub fn measure(&mut self, key: u64, h: f32) -> bool {
        let h = h.max(1.0);
        match self.heights.get(&key) {
            Some(old) if (old - h).abs() <= 0.25 => false,
            _ => {
                self.heights.insert(key, h);
                self.dirty = true;
                true
            }
        }
    }

    /// The height assumed for an item.
    pub fn height_of(&self, key: u64) -> f32 {
        self.heights.get(&key).copied().unwrap_or(ESTIMATE)
    }

    /// Top of item `i` and its height.
    pub fn rect_of(&self, i: usize) -> (f32, f32) {
        (self.offsets[i], self.offsets[i + 1] - self.offsets[i])
    }

    /// Total content height for the current keys.
    pub fn content_height(&self) -> f32 {
        self.offsets.last().copied().unwrap_or(0.0)
    }

    /// Index of the item containing `y`.
    pub fn item_at(&self, y: f32) -> usize {
        let n = self.keys.len();
        if n == 0 {
            return 0;
        }
        self.offsets
            .partition_point(|o| *o <= y)
            .saturating_sub(1)
            .min(n - 1)
    }

    /// Lays out `keys` (with which of them are rows) and returns the offset the scroll area must
    /// show, or `None` to leave it alone. Pinned or at the bottom: the end; otherwise the anchor
    /// row keeps its place.
    pub fn layout(&mut self, keys: &[u64], is_row: &[bool], viewport: f32) -> Option<f32> {
        let changed = keys != self.keys.as_slice();
        // The view got taller or shorter (the composer grew): a pinned reader stays pinned.
        let resized = (viewport - self.viewport).abs() > 0.5;
        if !changed && !self.dirty && !resized {
            return None;
        }
        // Decided from what was on screen BEFORE this layout moves it.
        let keep_bottom = self.keep_bottom_before();
        self.keys = keys.to_vec();
        self.is_row = is_row.to_vec();
        self.viewport = viewport;
        self.offsets.clear();
        self.offsets.reserve(keys.len() + 1);
        let mut y = 0.0;
        self.offsets.push(0.0);
        for k in keys {
            y += self.heights.get(k).copied().unwrap_or(ESTIMATE);
            self.offsets.push(y);
        }
        self.dirty = false;
        let total = y;
        let target = if keep_bottom {
            (total - viewport).max(0.0)
        } else if let Some((k, rel)) = self.anchor
            && let Some(i) = keys.iter().position(|x| *x == k)
        {
            (self.offsets[i] - rel).clamp(0.0, (total - viewport).max(0.0))
        } else {
            self.offset.clamp(0.0, (total - viewport).max(0.0))
        };
        Some(target)
    }

    fn keep_bottom_before(&self) -> bool {
        self.pin || self.stick || is_at_bottom(self.offset, self.viewport, self.total)
    }

    /// Records where the scroll area ended up after the frame. `user_scrolled` is true when the
    /// reader moved it (a wheel or a drag): that cancels an unfulfilled pin.
    pub fn observe(&mut self, offset: f32, viewport: f32, total: f32, user_scrolled: bool) {
        self.offset = offset;
        self.viewport = viewport;
        self.total = total;
        let at_bottom = is_at_bottom(offset, viewport, total);
        if user_scrolled && !at_bottom {
            self.pin = false;
        }
        if at_bottom {
            // A pin is fulfilled once the end is in view; the stickiness carries it forward.
            self.pin = false;
        }
        self.stick = at_bottom || (self.pin && !user_scrolled);
        if !self.keys.is_empty() {
            // The first row whose bottom is below the viewport top.
            let start = self.item_at(offset);
            let mut found = (start..self.keys.len()).find(|i| self.is_row[*i]);
            if found.is_none() {
                found = (0..=start.min(self.keys.len() - 1))
                    .rev()
                    .find(|i| self.is_row[*i]);
            }
            self.anchor = found.map(|i| (self.keys[i], self.offsets[i] - offset));
        }
    }

    /// The top element is within [`PAGINATE_MARGIN`] of the view.
    pub fn top_near(&self) -> bool {
        let h0 = self.offsets.get(1).copied().unwrap_or(0.0);
        self.offset < h0 + PAGINATE_MARGIN
    }
}

/// When does the top element ask for another page? At most once per page: re-armed when a page
/// finishes (`Loading…` ends), never automatic after an error (MATRIX-51).
#[derive(Debug, Clone, Default)]
pub struct AutoPaginate {
    requested: bool,
    was_loading: bool,
}

impl AutoPaginate {
    /// Called every frame; `true` means "ask for a page now".
    pub fn poll(&mut self, near: bool, loading: bool, at_start: bool, error: bool) -> bool {
        if self.was_loading && !loading {
            self.requested = false;
        }
        self.was_loading = loading;
        if near && !loading && !at_start && !error && !self.requested {
            self.requested = true;
            return true;
        }
        false
    }

    /// A different room.
    pub fn reset(&mut self) {
        *self = AutoPaginate::default();
    }

    /// A manual request (the click on `Load earlier messages` / `Retry`) counts as one.
    pub fn manual(&mut self) {
        self.requested = true;
    }
}
