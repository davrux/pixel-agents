//! UI-63 / UI-27 / UI-30 / UI-48: every symbol and emoji the chrome types must reach the screen as
//! its own picture, not as the `.notdef` box. The kittest tests read AccessKit labels and cannot
//! see this, so this renders through the application's own text system (`text_system(false)`:
//! bundled fonts only, as on a machine with no fontconfig) and reads the atlas pixels.
#![allow(clippy::print_stderr)]

use pa_text::{Align, FontSet, RichText, TextParams, TextSystem};

/// The application's bundled set (`pa-app/src/bundled_fonts.rs`), read from the same files.
fn bundled_system() -> TextSystem {
    let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let rd = |p: &str| -> std::sync::Arc<[u8]> { std::fs::read(d.join(p)).unwrap().into() };
    let f = |n: &str| rd(&format!("../pa-app/assets/fonts/{n}"));
    TextSystem::new(FontSet {
        bundled: vec![
            rd("../pa-kit/assets/fonts/FSPixelSansUnicode-Regular.ttf"),
            f("NotoSansSymbols-Text.ttf"),
            f("NotoSansSymbols2-Text.ttf"),
            f("NotoSansMath-Regular.ttf"),
            f("NotoColorEmoji.ttf"),
        ],
        system_fallback: false,
        ..Default::default()
    })
}

/// What `client/src` types as chrome glyphs: the HUD strip, menu bar, close chips, call controls.
const SYMBOLS: &[&str] = &[
    "\u{2630}", "\u{2605}", "\u{2B06}", "\u{2715}", "\u{2713}", "\u{2699}", "\u{25C0}", "\u{25B6}",
    "\u{26F6}", "\u{22EE}", "\u{21BA}", "\u{2709}", "\u{270E}", "\u{25CF}", "\u{2248}", "\u{2191}",
    "\u{2193}", "\u{2190}", "\u{2192}", "\u{29C9}", "\u{25A6}", "\u{2205}", "\u{2298}", "\u{229E}",
    "\u{232B}", "\u{238B}", "\u{23F8}", "\u{23F9}", "\u{29BF}", "\u{2328}", "\u{2264}", "\u{2212}",
    "\u{22EF}",
];
const EMOJI: &[&str] = &[
    "\u{1F512}",
    "\u{1F4CE}",
    "\u{1F50A}",
    "\u{1F4F7}",
    "\u{1F465}",
    "\u{1F3A7}",
    "\u{1F399}",
    "\u{1F6AA}",
    "\u{2615}",
    "\u{1F60A}",
    "\u{1F5BC}",
    "\u{1F441}",
    "\u{1F6AB}",
    "\u{1F3C6}",
    "\u{1F4AB}",
    "\u{1F451}",
    "\u{2764}\u{FE0F}",
    "\u{2728}",
    "\u{1F4A7}",
    "\u{1F4FA}",
];

fn ink(sys: &mut TextSystem, s: &str) -> (Vec<u8>, bool) {
    let l = sys.layout(
        &RichText::plain(s),
        TextParams {
            size: 32.0,
            line_height: 0.0,
            color: [255, 255, 255, 255],
        },
        None,
        Align::Start,
    );
    let quads = l.quads().to_vec();
    assert!(!quads.is_empty(), "{s:?}: no glyph quad at all");
    let q = quads[0];
    let atlas = sys.atlas();
    let ps = atlas.page_size() as usize;
    let px = atlas.page_pixels(q.page).expect("page");
    let (x0, y0, x1, y1) = (
        q.uv[0] as usize,
        q.uv[1] as usize,
        q.uv[2] as usize,
        q.uv[3] as usize,
    );
    let mut out = Vec::new();
    for y in y0..y1 {
        out.extend_from_slice(&px[(y * ps + x0) * 4..(y * ps + x1) * 4]);
    }
    (out, q.is_color)
}

#[test]
fn chrome_symbols_are_not_notdef_boxes() {
    let mut sys = bundled_system();
    // A codepoint no bundled font has: what the user saw for every missing symbol.
    let (notdef, _) = ink(&mut sys, "\u{10FFFD}");
    for s in SYMBOLS {
        let (px, color) = ink(&mut sys, s);
        assert!(px != notdef, "{s:?} draws the .notdef box");
        assert!(px.chunks(4).any(|p| p[3] > 0), "{s:?} drew nothing");
        assert!(!color, "{s:?} is text-default and must stay a tinted glyph");
    }
}

#[test]
fn chrome_emoji_are_colour_pictures() {
    let mut sys = bundled_system();
    let (notdef, _) = ink(&mut sys, "\u{10FFFD}");
    for s in EMOJI {
        let (px, color) = ink(&mut sys, s);
        assert!(px != notdef, "{s:?} draws the .notdef box");
        assert!(color, "{s:?} is not a colour glyph");
    }
}

/// The same fonts registered as `'static` borrows (no copy) and as owned `Arc`s shape and
/// rasterise every glyph identically: the borrow changes where the bytes live, nothing else.
#[test]
fn static_fonts_draw_the_same_glyphs_as_owned_ones() {
    let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = [
        "../pa-kit/assets/fonts/FSPixelSansUnicode-Regular.ttf",
        "../pa-app/assets/fonts/NotoSansSymbols-Text.ttf",
        "../pa-app/assets/fonts/NotoSansSymbols2-Text.ttf",
        "../pa-app/assets/fonts/NotoSansMath-Regular.ttf",
        "../pa-app/assets/fonts/NotoColorEmoji.ttf",
    ];
    let bytes: Vec<&'static [u8]> = files
        .iter()
        .map(|f| &*Box::leak(std::fs::read(d.join(f)).unwrap().into_boxed_slice()))
        .collect();
    let mut owned = TextSystem::new(FontSet {
        bundled: bytes.iter().map(|b| std::sync::Arc::from(*b)).collect(),
        system_fallback: false,
        ..Default::default()
    });
    let mut borrowed = TextSystem::new(FontSet {
        bundled_static: bytes,
        system_fallback: false,
        ..Default::default()
    });
    for s in [
        "\u{1F600}",
        "\u{2630}",
        "\u{2605}",
        "\u{2B06}",
        "\u{2248}",
        "A",
    ] {
        let a = ink(&mut owned, s);
        let b = ink(&mut borrowed, s);
        assert_eq!(a, b, "{s:?} differs between owned and borrowed fonts");
        assert!(a.0.chunks(4).any(|p| p[3] > 0), "{s:?} drew nothing");
    }
}
