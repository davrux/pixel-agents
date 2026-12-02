//! The binary's exit paths that need no window.

use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pixel-webhost"))
}

#[test]
fn bad_arguments_exit_2_with_a_reason() {
    for args in [
        vec![],
        vec!["--kind", "cabinet"],
        vec!["--socket", "x", "--kind", "tv"],
        vec!["--wat"],
    ] {
        let out = bin().args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
}

#[test]
fn an_unreachable_host_socket_exits_3_before_any_window_is_made() {
    let out = bin()
        .args(["--socket", "pixel-webhost-nobody-listens-here", "--kind", "cabinet"])
        // No display at all: proves nothing is created before the socket is.
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
