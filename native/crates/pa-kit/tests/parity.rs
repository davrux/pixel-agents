//! The strings, the alphabet and the skin colours the kit hard-codes are read back from the
//! TypeScript sources they were taken from (read-only: `client/src/ui/dialog.ts`, `paSkin.ts`,
//! `shared/generatePassword.ts`), so a change there fails here instead of drifting.

use std::path::Path;

use pa_kit::dialogs::{GENERATE_PASSWORD, HIDE_PASSWORD, PASSWORD_ALPHABET, SHOW_PASSWORD};
use pa_kit::{CLOSE_GLYPH, DANGER_TEXT, ERROR_TEXT, HOVER_FILL, PRIMARY_HOVER, SEPARATOR, tokens};

fn ts(rel: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../client/src")
        .join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn dialog_strings_are_the_originals() {
    let d = ts("ui/dialog.ts");
    for s in [
        SHOW_PASSWORD,
        HIDE_PASSWORD,
        GENERATE_PASSWORD,
        "👁",
        "🙈",
        "🎲",
        "Cancel",
        "'OK'",
    ] {
        assert!(d.contains(s), "dialog.ts no longer contains {s:?}");
    }
    assert!(d.contains("max-width:24rem"), "box width");
    assert!(d.contains("padding:1.1rem 1.2rem"), "box padding");
    assert!(d.contains("rgba(0,0,0,.55)"), "backdrop");
}

#[test]
fn password_alphabet_is_the_original() {
    let g = ts("shared/generatePassword.ts");
    assert!(
        g.contains(&format!("'{PASSWORD_ALPHABET}'")),
        "alphabet changed in generatePassword.ts"
    );
    assert!(g.contains("length = 12"));
}

#[test]
fn skin_colours_are_the_originals() {
    let skin = ts("ui/paSkin.ts").to_ascii_lowercase();
    let d = ts("ui/dialog.ts").to_ascii_lowercase();
    let hex = |c: egui::Color32| {
        let h = c.to_hex();
        h[..7].to_owned()
    };
    for (name, c, src) in [
        ("PRIMARY_HOVER", PRIMARY_HOVER, &skin),
        ("HOVER_FILL", HOVER_FILL, &skin),
        ("SEPARATOR", SEPARATOR, &skin),
        ("CLOSE_GLYPH", CLOSE_GLYPH, &skin),
        ("DANGER_TEXT", DANGER_TEXT, &skin),
        ("ERROR_TEXT", ERROR_TEXT, &d),
        ("SEGMENT_ON", tokens::SEGMENT_ON, &skin),
        ("DEEP_INSET", tokens::DEEP_INSET, &skin),
        ("LIVE", tokens::LIVE, &skin),
        ("HIGHLIGHT", tokens::HIGHLIGHT, &skin),
        ("BEVEL_TOP", tokens::BEVEL_TOP, &skin),
        ("PANEL_BEVEL_BOTTOM", tokens::PANEL_BEVEL_BOTTOM, &skin),
        ("PRIMARY_BOTTOM", tokens::PRIMARY_BOTTOM, &skin),
        ("DANGER_TOP", tokens::DANGER_TOP, &skin),
    ] {
        assert!(
            src.contains(&hex(c)),
            "{name} {} is not in the TS skin",
            hex(c)
        );
    }
}
