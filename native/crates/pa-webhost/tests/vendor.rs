//! The vendored js-dos is the client's js-dos, byte for byte, and everything the cabinet needs is
//! compiled in.

use pa_webhost::Kind;
use pa_webhost::assets::{ASSETS, Route, route};

#[test]
fn vendored_jsdos_equals_the_clients_when_the_checkout_has_it() {
    let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let client = crate_dir.join("../../../client/public/jsdos");
    if !client.exists() {
        eprintln!("client/public/jsdos not present: comparing nothing");
        return;
    }
    let mut n = 0;
    for (path, _, bytes) in ASSETS {
        let Some(rel) = path.strip_prefix("/jsdos/") else {
            continue;
        };
        let theirs = std::fs::read(client.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert!(
            &theirs[..] == *bytes,
            "{rel} differs from client/public/jsdos; re-copy it"
        );
        n += 1;
    }
    assert!(
        n >= 9,
        "js-dos.js, its stylesheet and the seven emulator files: {n}"
    );
}

#[test]
fn every_file_js_dos_loads_by_name_is_served() {
    // emulators.js names these relative to pathPrefix; a missing one is a boot that hangs.
    for f in [
        "emulators.js",
        "wdosbox.js",
        "wdosbox.wasm",
        "webrtcnet.mjs",
        "webrtcnet.wasm",
        "wlibzip.js",
        "wlibzip.wasm",
    ] {
        let r = route(Kind::Cabinet, &format!("/jsdos/emulators/{f}"));
        assert!(matches!(r, Route::Asset { .. }), "{f}: {r:?}");
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/jsdos");
    let emulators = std::fs::read_to_string(dir.join("emulators/emulators.js")).unwrap();
    let player = std::fs::read_to_string(dir.join("js-dos.js")).unwrap();
    for needle in ["wdosbox.js", "wdosbox.wasm", "wlibzip.js"] {
        assert!(
            emulators.contains(needle),
            "emulators.js no longer mentions {needle}"
        );
    }
    // The IPX transport is loaded by the player itself, relative to pathPrefix.
    assert!(
        player.contains("webrtcnet.mjs"),
        "js-dos.js no longer mentions webrtcnet.mjs"
    );
}

#[test]
fn the_pages_reference_only_files_that_are_served() {
    for (kind, html) in [
        (Kind::Cabinet, pa_webhost::assets::CABINET_HTML),
        (Kind::Iframe, pa_webhost::assets::IFRAME_HTML),
    ] {
        for attr in ["src=\"", "href=\""] {
            for part in html.split(attr).skip(1) {
                let url = part.split('"').next().unwrap();
                assert!(
                    url.starts_with('/'),
                    "{url}: pages use absolute paths on their own origin"
                );
                assert!(
                    matches!(route(kind, url), Route::Asset { .. }),
                    "{kind:?}: {url} is not served"
                );
            }
        }
    }
    // The stylesheets' font URL too.
    for css in ["page/cabinet.css", "page/iframe.css"] {
        let text =
            std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(css))
                .unwrap();
        let url = text
            .split("url('")
            .nth(1)
            .unwrap()
            .split('\'')
            .next()
            .unwrap()
            .to_owned();
        assert!(
            matches!(route(Kind::Cabinet, &url), Route::Asset { .. }),
            "{css}: {url}"
        );
    }
}

#[test]
fn no_page_loads_anything_from_the_network_by_itself() {
    for f in [
        "page/cabinet.html",
        "page/iframe.html",
        "page/boot.js",
        "page/core.js",
        "page/cabinet.css",
        "page/iframe.css",
    ] {
        let text =
            std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(f))
                .unwrap();
        // Only the iframe's own `frame.src = url` ever takes an external address, and that is a
        // variable, so no literal http(s) URL may appear.
        for (i, _) in text.match_indices("http") {
            let rest = &text[i..];
            assert!(
                !rest.starts_with("http://") && !rest.starts_with("https://")
                    || is_comment_or_rule(&text, i),
                "{f}: literal URL near byte {i}"
            );
        }
    }
}

/// `https://` appears in boot.js as the scheme the iframe rule tests for, and in comments.
fn is_comment_or_rule(text: &str, at: usize) -> bool {
    let line_start = text[..at].rfind('\n').map_or(0, |p| p + 1);
    let line = &text[line_start..text[at..].find('\n').map_or(text.len(), |p| at + p)];
    line.trim_start().starts_with('*')
        || line.trim_start().starts_with("//")
        || line.contains("toLowerCase() !== 'https://'")
}

#[test]
fn emulatorjs_engine_is_pinned_by_a_lock_that_names_what_the_page_loads() {
    let scripts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts");
    let lock = std::fs::read_to_string(scripts.join("emulatorjs.lock")).expect("emulatorjs.lock");
    assert!(lock.lines().next().unwrap().starts_with("version "), "pins a release, not `stable`");
    for f in [
        "loader.js",
        "emulator.min.js",
        "emulator.min.css",
        "localization/en-US.json",
        "cores/fceumm-wasm.data",
        "cores/fceumm-legacy-wasm.data",
        "cores/fbneo-wasm.data",
        "cores/fbneo-legacy-wasm.data",
    ] {
        let line = lock.lines().find(|l| l.split(' ').next() == Some(f));
        let sha = line.unwrap_or_else(|| panic!("{f} is not pinned")).split(' ').nth(1).unwrap();
        assert!(sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()), "{f}: {sha}");
    }
    assert!(scripts.join("vendor-emulatorjs.sh").exists());
    // When this machine has fetched it, the page's per-launch re-injection must be safe.
    let loader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tools/emulatorjs/data/loader.js");
    if let Ok(src) = std::fs::read_to_string(loader) {
        assert!(src.contains("typeof EmulatorJS === \"undefined\""), "loader.js is not patched");
    }
}

#[test]
fn rom_route_still_hides_the_directory_from_the_page() {
    // The probe and the GET must name the same host path, or the cache never hits.
    let a = route(Kind::Cabinet, "/rom/arkgcbla.zip");
    let b = route(Kind::Cabinet, "/rom/arkgcbla.zip?v=abc");
    assert_eq!(a, b);
}
