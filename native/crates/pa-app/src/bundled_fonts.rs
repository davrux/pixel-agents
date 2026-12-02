//! The fonts the application bundles for chrome text (UI-63, DEV-APP-8, DEV-KIT-2).
//!
//! FS Pixel Sans lacks U+2630, U+2605, U+2B06 and the like, and the browser used to take those
//! from a system font. The native stack must not depend on one, so the full Noto Color Emoji
//! (CBDT) and the two Noto symbol fonts are bundled (OFL 1.1, `assets/fonts/README.md`).

/// Noto Sans Symbols without the emoji-by-default code points (`make-symbol-fonts.sh`).
pub const SYMBOLS: &[u8] = include_bytes!("../assets/fonts/NotoSansSymbols-Text.ttf");
/// Symbols 2, cut the same way: the trigram, stars, geometric shapes and arrows Symbols lacks.
pub const SYMBOLS2: &[u8] = include_bytes!("../assets/fonts/NotoSansSymbols2-Text.ttf");
/// Math operators: U+22EE, U+2248, U+2212, U+29C9 and the other technical marks.
pub const MATH: &[u8] = include_bytes!("../assets/fonts/NotoSansMath-Regular.ttf");
/// The full colour-emoji font.
pub const EMOJI: &[u8] = include_bytes!("../assets/fonts/NotoColorEmoji.ttf");

/// The bundled font files in registration order: FS Pixel Sans wins every code point it has.
///
/// They are `'static` already (`include_bytes!`), and the text system registers them as they are:
/// copying them into an `Arc<[u8]>` put 13.5 MB (the emoji font alone is 10.7) on the heap beside
/// the same bytes in the executable's `.rodata`.
pub fn bundled() -> Vec<&'static [u8]> {
    vec![pa_kit::FS_PIXEL_SANS, SYMBOLS, SYMBOLS2, MATH, EMOJI]
}
