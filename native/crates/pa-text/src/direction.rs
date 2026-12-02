//! Paragraph base direction: the first-strong rule of HTML `dir="auto"` (UAX #9 P2 and P3).

use unicode_bidi::{BidiClass, bidi_class};

/// Paragraph base direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Left to right.
    Ltr,
    /// Right to left.
    Rtl,
}

/// First-strong direction (HTML `dir="auto"`): the first strong character decides; none → LTR.
///
/// This is UAX #9 rule P2 *without* skipping isolates: Chromium (checked against 276 recorded
/// strings, `tests/chromium.rs`) lets a strong character inside an isolate decide the direction of
/// the element, so `RLI א PDI a` is right-to-left there, whatever the letter of the Unicode
/// Standard says. Isolate and embedding characters themselves are neutral.
pub fn base_direction(s: &str) -> Direction {
    for c in s.chars() {
        match bidi_class(c) {
            BidiClass::L => return Direction::Ltr,
            BidiClass::R | BidiClass::AL => return Direction::Rtl,
            _ => {}
        }
    }
    Direction::Ltr
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_strong_direction() {
        assert_eq!(base_direction("123 שלום abc"), Direction::Rtl);
        assert_eq!(base_direction("abc שלום"), Direction::Ltr);
        assert_eq!(base_direction("  42 "), Direction::Ltr);
        assert_eq!(base_direction("مرحبا"), Direction::Rtl);
        assert_eq!(base_direction(""), Direction::Ltr);
    }

    #[test]
    fn isolates_do_not_hide_their_content() {
        // What Chromium does, recorded: the Hebrew inside the isolate decides.
        assert_eq!(base_direction("\u{2067}\u{05d0}\u{2069}a"), Direction::Rtl);
        assert_eq!(base_direction("\u{2066}\u{05d0}"), Direction::Rtl);
        assert_eq!(base_direction("\u{2067}"), Direction::Ltr);
    }

    #[test]
    fn digits_and_punctuation_are_not_strong() {
        assert_eq!(base_direction("12:30 - (ok) שלום"), Direction::Ltr);
        assert_eq!(base_direction("12:30 - (!) שלום"), Direction::Rtl);
    }
}
