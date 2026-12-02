//! A host without fontconfig must still start: libfontconfig is opened at run time (fontique's
//! `fontconfig-dlopen`), never linked. Its own binary, because the check reads which libraries
//! this PROCESS has loaded and a sibling test enabling system fonts would change the answer.
#![cfg(target_os = "linux")]
#![allow(clippy::print_stderr)]

mod common;

use pa_text::*;

fn loaded(lib: &str) -> bool {
    std::fs::read_to_string("/proc/self/maps")
        .expect("/proc/self/maps")
        .lines()
        .any(|l| l.contains(lib))
}

fn params() -> TextParams {
    TextParams {
        size: 16.0,
        line_height: 0.0,
        color: [255; 4],
    }
}

/// One test, in order: the first half reads process-wide state the second half changes.
#[test]
fn fontconfig_is_opened_lazily_and_only_for_system_fonts() {
    // A link-time dependency is mapped before main; a dlopen is not.
    assert!(
        !loaded("libfontconfig"),
        "libfontconfig is a hard dependency of the binary: fontique needs `fontconfig-dlopen`"
    );
    let mut sys = common::system();
    let l = sys.layout(
        &RichText::plain("Hello שלום ☕"),
        params(),
        None,
        Align::Start,
    );
    assert!(!l.quads().is_empty());
    assert!(
        !loaded("libfontconfig"),
        "system_fallback = false must never touch fontconfig"
    );

    // With system fonts allowed the library is opened now, or its absence is shrugged off:
    // either way the text is drawn.
    let t = std::time::Instant::now();
    let mut sys = TextSystem::new(FontSet {
        bundled: vec![common::font("FSPixelSansUnicode-Regular.ttf")],
        system_fallback: true,
        ..Default::default()
    });
    let l = sys.layout(&RichText::plain("Hello"), params(), None, Align::Start);
    eprintln!(
        "system fallback on, fontconfig {}: {:?}",
        if loaded("libfontconfig") {
            "loaded"
        } else {
            "absent"
        },
        t.elapsed()
    );
    assert!(!l.quads().is_empty());
}
