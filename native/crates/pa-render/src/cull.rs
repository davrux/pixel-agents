//! RENDER-26: culling of the statics with a quantised recompute (`PhaserRenderer.cullStatics`).
//!
//! The visible set is recomputed only when the view rectangle, padded by one tile and quantised to
//! whole tiles, changes; it is compared against the padded view of the frame that changed the key,
//! not the quantised one. Standing still therefore costs nothing, and the one tile of padding is
//! what covers both the quantisation and a view that moved less than a tile since.

use crate::project::{CULL_PAD, WorldView, js_round};

/// The tile size the cull quantises to.
pub const CULL_TILE: f64 = 16.0;

/// The quantised key of a view: `round(x1/16), round(y1/16), round(x2/16), round(y2/16)` of the
/// padded rectangle.
pub fn cull_key(view: &WorldView) -> [i64; 4] {
    let x1 = view.x - CULL_PAD;
    let y1 = view.y - CULL_PAD;
    let x2 = view.right() + CULL_PAD;
    let y2 = view.bottom() + CULL_PAD;
    let q = |v: f64| js_round(v / CULL_TILE) as i64;
    [q(x1), q(y1), q(x2), q(y2)]
}

/// Visibility state of one static layer.
#[derive(Debug, Default)]
pub struct Culler {
    last: Option<[i64; 4]>,
    visible: Vec<bool>,
    drawn: u32,
}

impl Culler {
    /// An empty culler: everything visible until the first [`Culler::update`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget the last key (a rebuilt layer: `buildStatic` sets `culledView = ''`) and mark
    /// `n` statics visible, as a freshly built layer is until the next active frame.
    pub fn reset(&mut self, n: usize) {
        self.last = None;
        self.visible.clear();
        self.visible.resize(n, true);
        self.drawn = n as u32;
    }

    /// Whether the static at `i` is currently visible.
    pub fn is_visible(&self, i: usize) -> bool {
        self.visible.get(i).copied().unwrap_or(true)
    }

    /// The visibility flags.
    pub fn flags(&self) -> &[bool] {
        &self.visible
    }

    /// How many statics are visible (the perf overlay's `cull` count).
    pub fn drawn(&self) -> u32 {
        self.drawn
    }

    /// The key of the last recompute, if any.
    pub fn last_key(&self) -> Option<[i64; 4]> {
        self.last
    }

    /// Recompute when the quantised key changed. `boxes` are `[left, top, right, bottom]` in f32
    /// (what Phaser's `staticBox` is). Returns whether the visible set was recomputed.
    pub fn update(&mut self, view: &WorldView, boxes: &[[f32; 4]]) -> bool {
        let key = cull_key(view);
        if self.visible.len() != boxes.len() {
            self.reset(boxes.len());
        }
        if self.last == Some(key) {
            return false;
        }
        self.last = Some(key);
        let x1 = view.x - CULL_PAD;
        let y1 = view.y - CULL_PAD;
        let x2 = view.right() + CULL_PAD;
        let y2 = view.bottom() + CULL_PAD;
        let mut drawn = 0;
        for (flag, b) in self.visible.iter_mut().zip(boxes) {
            let seen = f64::from(b[0]) <= x2
                && f64::from(b[2]) >= x1
                && f64::from(b[1]) <= y2
                && f64::from(b[3]) >= y1;
            if seen {
                drawn += 1;
            }
            *flag = seen;
        }
        self.drawn = drawn;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(x: f64, y: f64, w: f64, h: f64) -> WorldView {
        WorldView {
            x,
            y,
            width: w,
            height: h,
        }
    }

    #[test]
    fn render_26_recomputes_only_when_the_quantised_key_changes() {
        let boxes = [[0.0, 0.0, 16.0, 16.0], [1000.0, 0.0, 1016.0, 16.0]];
        let mut c = Culler::new();
        assert!(c.update(&view(0.0, 0.0, 100.0, 100.0), &boxes));
        assert_eq!(c.flags(), &[true, false]);
        // A sub-tile move that keeps the key.
        assert!(!c.update(&view(1.0, 1.0, 100.0, 100.0), &boxes));
        // A move across a quantum.
        assert!(c.update(&view(900.0, 0.0, 100.0, 100.0), &boxes));
        assert_eq!(c.flags(), &[false, true]);
        assert_eq!(c.drawn(), 1);
    }

    #[test]
    fn a_rebuilt_layer_is_fully_visible_until_the_next_update() {
        let mut c = Culler::new();
        c.reset(3);
        assert_eq!(c.flags(), &[true, true, true]);
        assert_eq!(c.last_key(), None);
    }
}
