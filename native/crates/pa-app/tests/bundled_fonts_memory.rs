//! The bundled fonts are registered as borrows of the executable's `.rodata`, not copied: building
//! the application's text system must not put the 13.5 MB of font files on the heap again
//! (measured before the change: +13.5 MB of anonymous memory, the emoji font alone 10.7).
#![cfg(target_os = "linux")]

fn anonymous_kb() -> u64 {
    let s = std::fs::read_to_string("/proc/self/smaps_rollup").expect("smaps_rollup");
    s.lines()
        .find_map(|l| l.strip_prefix("Anonymous:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .expect("Anonymous line")
}

#[test]
fn the_application_text_system_adds_under_two_megabytes_of_anonymous_memory() {
    let before = anonymous_kb();
    let mut sys = pa_app::egui_layer::text_system(false);
    let built = anonymous_kb().saturating_sub(before);
    assert!(
        built < 2048,
        "building the text system grew anonymous memory by {built} kB"
    );
    // shaping one emoji and one symbol touches the fonts the way a first frame does
    for s in ["\u{1F600}", "\u{2630}"] {
        let _ = sys.layout(
            &pa_text::RichText::plain(s),
            pa_text::TextParams {
                size: 16.0,
                line_height: 0.0,
                color: [255; 4],
            },
            None,
            pa_text::Align::Start,
        );
    }
    let grew = anonymous_kb().saturating_sub(before);
    // what shaping adds is the glyph atlas page and parley's caches (2.3 MB measured), not fonts;
    // a copy of the font files would be 13.5 MB on top.
    assert!(
        grew < 6 * 1024,
        "the text system grew anonymous memory by {grew} kB"
    );
    drop(sys);
}
