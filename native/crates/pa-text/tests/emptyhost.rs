//! A host that has no system fonts at all: `TextSystem` starts, reports it, and draws from the
//! bundle. A file of its own so the re-run below shares no process with a test that loaded
//! fontconfig normally.
#![cfg(target_os = "linux")]

mod common;

use pa_text::*;

fn params() -> TextParams {
    TextParams {
        size: 16.0,
        line_height: 0.0,
        color: [255; 4],
    }
}

/// With a fontconfig that knows no fonts (what a host without the library gives: on a host where the library
/// is missing: no system family at all) the system starts, says so, and draws from the bundle.
/// Re-runs this binary with `FONTCONFIG_FILE` pointing at an empty configuration, because the
/// environment has to be right before fontconfig first initialises and the workspace forbids
/// `unsafe` (so `set_var` is out).
#[test]
fn an_empty_font_host_runs_on_the_bundle() {
    const CHILD: &str = "PA_TEXT_EMPTY_FONT_HOST";
    if std::env::var_os(CHILD).is_some() {
        let mut sys = TextSystem::new(FontSet {
            bundled: vec![
                common::font("FSPixelSansUnicode-Regular.ttf"),
                common::font("NotoSansHebrew-Regular.ttf"),
            ],
            system_fallback: true,
            ..Default::default()
        });
        assert!(
            !sys.has_system_fonts(),
            "the empty configuration found fonts"
        );
        let l = sys.layout(&RichText::plain("Hello שלום"), params(), None, Align::Start);
        assert_eq!(
            l.quads().len(),
            "Hello שלום".chars().filter(|c| *c != ' ').count()
        );
        return;
    }
    let dir = std::env::temp_dir().join(format!("pa-text-nofonts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let conf = dir.join("fonts.conf");
    std::fs::write(
        &conf,
        "<?xml version=\"1.0\"?><!DOCTYPE fontconfig SYSTEM \"fonts.dtd\"><fontconfig></fontconfig>",
    )
    .unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "an_empty_font_host_runs_on_the_bundle",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env("FONTCONFIG_FILE", &conf)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "child failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
