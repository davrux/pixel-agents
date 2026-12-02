//! The token colours are CLAUDE.md's list, and nothing deprecated is used anywhere in the crate.

use std::collections::BTreeSet;
use std::path::Path;

use pa_kit::tokens;

fn claude_md() -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../CLAUDE.md");
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// Every `#rrggbb` in a text.
fn hexes(s: &str) -> BTreeSet<String> {
    let b = s.as_bytes();
    let mut out = BTreeSet::new();
    let mut i = 0;
    while i + 7 <= b.len() {
        if b[i] == b'#' && b[i + 1..i + 7].iter().all(u8::is_ascii_hexdigit) {
            out.insert(s[i..i + 7].to_ascii_lowercase());
            i += 7;
        } else {
            i += 1;
        }
    }
    out
}

fn tokens_section(md: &str) -> String {
    let a = md
        .find("Tokens (from uponu.com's palette)")
        .expect("tokens paragraph");
    let rest = &md[a..];
    let b = rest.find("**Deprecated").expect("deprecated paragraph");
    rest[..b].to_owned()
}

#[test]
fn every_claude_md_token_colour_is_a_token() {
    let md = claude_md();
    let section = tokens_section(&md);
    let wanted = hexes(&section);
    assert!(wanted.len() >= 20, "parsed too few colours: {wanted:?}");
    let have: BTreeSet<String> = tokens::ALL
        .iter()
        .map(|(_, c)| {
            let h = c.to_hex();
            h[..7].to_owned()
        })
        .collect();
    let missing: Vec<_> = wanted.difference(&have).collect();
    assert!(
        missing.is_empty(),
        "CLAUDE.md colours with no token: {missing:?}"
    );
    let extra: Vec<_> = have.difference(&wanted).collect();
    assert!(
        extra.is_empty(),
        "tokens CLAUDE.md does not list: {extra:?}"
    );
}

#[test]
fn border_is_two_px_of_the_border_token() {
    assert_eq!(tokens::BORDER_WIDTH, 2.0);
    assert_eq!(tokens::BORDER.to_hex(), "#0a0908ff");
    let md = claude_md();
    assert!(md.contains("Border **always `2px solid #0a0908`**"));
    assert_eq!(tokens::REM, 20.0);
}

/// `#rrggbb` as the `0xRR, 0xGG, 0xBB` the sources spell colours in.
fn rgb_literal(h: &str) -> String {
    let p = |i: usize| &h[i..i + 2];
    format!("0x{}, 0x{}, 0x{}", p(1), p(3), p(5))
}

#[test]
fn no_deprecated_colour_anywhere_in_src() {
    let md = claude_md();
    let dep_start = md.find("**Deprecated").expect("deprecated paragraph");
    let dep = &md[dep_start..dep_start + md[dep_start..].find("\n\n").unwrap()];
    let deprecated = hexes(dep);
    assert!(deprecated.len() >= 5, "parsed {deprecated:?}");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut checked = 0;
    for e in std::fs::read_dir(src).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_none_or(|x| x != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&p).unwrap().to_ascii_lowercase();
        checked += 1;
        for d in &deprecated {
            assert!(
                !text.contains(d.as_str()),
                "{} uses deprecated {d}",
                p.display()
            );
            assert!(
                !text.contains(&rgb_literal(d)),
                "{} uses deprecated {d} as an rgb literal",
                p.display()
            );
        }
    }
    assert!(checked >= 10);
}
