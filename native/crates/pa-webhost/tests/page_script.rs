//! Runs the page script's tests under Node (`page/test/*.test.mjs`): the cabinet logic against
//! fixtures recorded from the real ArcadeUI.ts, and boot.js against a fake DOM. They are part of
//! `cargo test` so the Rust and JavaScript halves cannot drift apart unnoticed.
//!
//! Node is a build-time tool here (it already is for the fixture generators). Where it is missing
//! the test says so and passes; CI installs it and sets `PIXEL_REQUIRE_NODE=1`, which turns the
//! skip into a failure.

use std::process::Command;

#[test]
fn page_script_passes_under_node() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("page/test");
    let out = match Command::new("node")
        .arg("--test")
        .arg(dir.join("page.test.mjs"))
        .arg(dir.join("boot.test.mjs"))
        .output()
    {
        Ok(o) => o,
        Err(e) => {
            assert!(
                std::env::var_os("PIXEL_REQUIRE_NODE").is_none(),
                "node is required here but could not be run: {e}"
            );
            eprintln!("SKIPPED (node not found): the page script was not tested");
            return;
        }
    };
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "node tests failed:\n{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("# pass") || text.contains("ℹ pass"), "{text}");
}
