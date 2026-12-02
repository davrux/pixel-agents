//! Selection across consecutive blocks (a chat log, a timeline): one anchor and one focus, each a
//! `(block index, byte offset)`, and the logical text between them.

use std::ops::Range;

/// Selection across consecutive blocks (chat log, timeline).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlockSelection {
    /// `(block index, cursor)` where the drag started.
    pub anchor: Option<(usize, usize)>,
    /// `(block index, cursor)` where it is now.
    pub focus: Option<(usize, usize)>,
}

impl BlockSelection {
    /// Starts a selection at `(block, byte)`; anchor and focus are the same point.
    pub fn begin(&mut self, block: usize, byte: usize) {
        self.anchor = Some((block, byte));
        self.focus = Some((block, byte));
    }

    /// Moves the focus; starts a selection there if there is none.
    pub fn extend(&mut self, block: usize, byte: usize) {
        if self.anchor.is_none() {
            self.anchor = Some((block, byte));
        }
        self.focus = Some((block, byte));
    }

    /// Selects everything in `blocks` (`lens` are their byte lengths).
    pub fn select_all(&mut self, lens: &[usize]) {
        match lens.last() {
            None => self.clear(),
            Some(&last) => {
                self.anchor = Some((0, 0));
                self.focus = Some((lens.len() - 1, last));
            }
        }
    }

    /// Drops the selection.
    pub fn clear(&mut self) {
        self.anchor = None;
        self.focus = None;
    }

    /// Nothing is selected: no anchor or focus, or both at the same point.
    pub fn is_empty(&self) -> bool {
        match (self.anchor, self.focus) {
            (Some(a), Some(f)) => a == f,
            _ => true,
        }
    }

    /// The two ends in document order, start first.
    pub fn ordered(&self) -> Option<((usize, usize), (usize, usize))> {
        match (self.anchor, self.focus) {
            (Some(a), Some(f)) if a != f => Some(if a <= f { (a, f) } else { (f, a) }),
            _ => None,
        }
    }

    /// The part of block `block` (of byte length `len`) that is selected, if any. A block strictly
    /// between the ends is selected whole; the end blocks are cut at the ends.
    pub fn range_in(&self, block: usize, len: usize) -> Option<Range<usize>> {
        let ((b0, c0), (b1, c1)) = self.ordered()?;
        if block < b0 || block > b1 {
            return None;
        }
        let start = if block == b0 { c0.min(len) } else { 0 };
        let end = if block == b1 { c1.min(len) } else { len };
        (start < end).then_some(start..end)
    }

    /// The logical text of the selection: the selected part of each block, blocks joined by `\n`.
    /// Ends that fall inside a UTF-8 sequence are moved inward, never split.
    pub fn copy_text<S: AsRef<str>>(&self, blocks: &[S]) -> String {
        let Some(((b0, _), (b1, _))) = self.ordered() else {
            return String::new();
        };
        let mut parts: Vec<&str> = Vec::new();
        let last = b1.min(blocks.len().saturating_sub(1));
        for (b, block) in blocks.iter().enumerate().take(last + 1).skip(b0) {
            let t = block.as_ref();
            // An empty block between the ends still contributes its line break.
            let r = self.range_in(b, t.len()).unwrap_or(0..0);
            let (mut s, mut e) = (r.start, r.end);
            while s < e && !t.is_char_boundary(s) {
                s += 1;
            }
            while e > s && !t.is_char_boundary(e) {
                e -= 1;
            }
            parts.push(&t[s..e]);
        }
        parts.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn across_three_blocks_copies_the_logical_text() {
        let blocks = ["hello world", "שלום עולם", "last line"];
        let mut s = BlockSelection::default();
        s.begin(0, 6); // "world"
        s.extend(2, 4); // "last"
        assert_eq!(s.copy_text(&blocks), "world\nשלום עולם\nlast");
        // Dragging backwards selects the same text.
        let mut r = BlockSelection::default();
        r.begin(2, 4);
        r.extend(0, 6);
        assert_eq!(r.copy_text(&blocks), s.copy_text(&blocks));
    }

    #[test]
    fn ranges_per_block() {
        let mut s = BlockSelection::default();
        s.begin(1, 2);
        s.extend(3, 5);
        assert_eq!(s.range_in(0, 10), None);
        assert_eq!(s.range_in(1, 10), Some(2..10));
        assert_eq!(s.range_in(2, 7), Some(0..7));
        assert_eq!(s.range_in(3, 10), Some(0..5));
        assert_eq!(s.range_in(4, 10), None);
    }

    #[test]
    fn empty_and_split_char() {
        let mut s = BlockSelection::default();
        assert!(s.is_empty());
        s.begin(0, 1);
        assert!(s.is_empty());
        assert_eq!(s.copy_text(&["abc"]), "");
        // Byte 1 is inside the two-byte 'é'; the cut moves inward.
        s.extend(0, 4);
        assert_eq!(s.copy_text(&["éab"]), "ab");
    }

    #[test]
    fn select_all() {
        let mut s = BlockSelection::default();
        s.select_all(&[3, 0, 2]);
        assert_eq!(s.copy_text(&["abc", "", "de"]), "abc\n\nde");
        s.select_all(&[]);
        assert!(s.is_empty());
    }
}
